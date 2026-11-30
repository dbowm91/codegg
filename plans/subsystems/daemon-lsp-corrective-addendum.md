# Daemon LSP Intelligence Corrective Addendum

Status: proposed

Planning baseline: `77f32ebed072dcbd58ae9981c7983eb50494a538` (2026-11-28, worktree
`feat-auto-20261128-8e1a8de3`). Revalidate current source before implementing any milestone.

Corrects: `plans/subsystems/daemon-lsp-frontend-convergence-roadmap.md` (closed — M001–M006).
Evidence: the 2026-11-28 LSP audit, findings L1–L16 in `agentfindings.md` (git-ignored, never
committed). That file is evidence, not authority; this addendum is the authority for scope.

Long-term references:
- `plans/000-long-term-specification.md` §§4, 13, 24–25
- `plans/001-terminology-and-domain-model.md`
- `plans/002-long-term-roadmap.md`

Related ADRs (all accepted; none reopened): ADR-0010 (shared client), ADR-0012 (native LSP
reads/diagnostics), ADR-0034 (daemon structural selection), ADR-0056 (typed daemon-owned LSP
operations).

## 1. Purpose and ownership boundary

The closed roadmap built a daemon-owned LSP architecture and closed M001–M006 on recorded
evidence. This addendum does **not** reopen a closed milestone. It records that three
invariants that workstream declared are not honoured by the shipped tables and by two error
folds, and brings the subsystem back to those invariants.

Ownership is unchanged and not renegotiated here: the daemon owns LSP process lifetime,
document sync, readiness, authorization and checked mutation; `codegg-client` owns
frontend-neutral request coordination; TUI and desktop own presentation only. Every milestone
below stays inside that boundary. None adds a second process owner, a frontend parser, or a
new protocol surface beyond the status vocabulary the existing DTOs already carry.

## 2. Work classification

### Invariants

- **I1 — one language authority.** Every language the product can detect resolves to a
  server definition that exists, and the mapping cannot drift from the definitions because it
  is derived from them.
- **I2 — a failure is reported as what it was.** Restart-race, timeout, cold, capacity and
  unsupported outcomes stay distinct. The closed roadmap's own invariant 3 already requires
  this; the defects below are violations, not new requirements.
- **I3 — one service per runtime.** No production path may synthesize a second
  `LspService` where a daemon-owned one was intended.

### Capabilities

- Editor parity for the three daemon-served read operations that have no editor entry point.

### Infrastructure

- The language/server authority and the single-service rule (M001, M003).

### Polish

- Resolution cost (M005) and per-server qualification breadth (M006).

## 3. Non-goals

- **Windows binary resolution.** The owner decided on 2026-11-28 that POSIX-only binary
  discovery is acceptable for now, so audit finding L4 is deferred rather than corrected.
  Nothing here forbids a later milestone; nothing here should be read as claiming Windows
  works.
- **Live-server default.** An unbounded `max_live_servers` is the recorded M006 policy
  ("opt-in bounded admission", "automatic idle retirement is not required"). Audit finding L9
  is therefore **not** a defect and is not corrected here.
- **The model-facing `lsp` tool surface.** Whether 24 operations plus 10 workflows should stay
  in one always-visible description is a product decision (audit L8), not a correctness
  defect. Not in this addendum.
- No new LSP features, no new servers beyond the three definition decisions in M001, no
  protocol transport change, no frontend cache.

## 4. Current state (evidence, no fragile line numbers)

`crates/egglsp/src/language.rs` hand-writes a 53-entry `language_id_to_server_id` alongside
`crates/egglsp/src/server.rs`'s 39 server definitions. `server.rs` already exposes
`find_server_for_language`, which searches the definitions by declared language, so the map
duplicates the definitions and has drifted from them:

| Defect | Evidence |
|---|---|
| 4 mapped ids have no definition (`sourcekit-lsp`, `lemminx`, `cmake-language-server`, `makefile-language-server`) | map vs `find_server` |
| 1 definition is unreachable (`swift-sourcekit` — the map spells Swift differently) | same |
| `sass` is mapped to the CSS server, but that definition does not declare the language | same |
| 48 of 53 entries agree with a projection over the definitions | measured |

A projection over `server_definitions()` would reproduce 48 of the 53 entries exactly, so the
drift is not a design difference — it is a duplicate that was never re-derived.

The only test touching these tables asserts a **count** (`defs.len() == 39` in
`crates/egglsp/tests/phase6_regression.rs`). A rename keeps the count; a mapped id with no
definition keeps the count. No `scripts/check_*` guard references either table.

`src/core/daemon_lsp.rs`'s `read_operation_error` maps exactly one error variant to
`Unsupported` and folds everything else — including the restart-race `ServerRestarted`, the
retryable `RequestTimeout`, and the capacity `LiveProcessBudgetExhausted` — into a single
`ServerFailed` denial. `LspReadDenial` has no retryable or capacity variant, so the caller
cannot distinguish them even if the mapping wanted to. In `crates/egglsp/src/error.rs` the
same collapse happens a second time: every unlisted variant becomes `Other`, and `Other`
becomes `InitializationCancelled`, so a cancel is indistinguishable from something that never
started cancelling.

Two resolution mechanisms run side by side. Launch resolves a file's server by language id;
the daemon read resolver resolves by **file extension**. A target whose definition declares no
extensions (Dockerfile is the named case) can never match the second, so a cold-looking
`Dockerfile` read returns `Ambiguous` in any workspace with two warm clients.

`src/tool/mod.rs` threads one service into the `lsp` and `lsp_read` registrations, but falls
back to constructing a fresh `LspService` from `LspConfig::default()` when none is supplied —
an empty-config service with its own process pool. The constrained-profile branch correctly
registers a `DisabledTool`; the unconstrained fallback silently substitutes a second authority.

## 5. Target architecture

No architectural change. Four properties hold at closure:

1. The language→server mapping is a function of `server_definitions()`. There is no second
   list to keep in sync, and a test proves both directions (language → definition, definition
   → language).
2. `LspReadDenial` and the read-status vocabulary can express *retryable*, *cold*, *capacity*
   and *unsupported* as different answers, and both error folds are total over the variants
   they consume.
3. One resolver answers "which server serves this file", used by launch and by reads.
4. A registry with no threaded LSP service refuses the LSP tools instead of constructing one.

## 6. Dependency graph

- **M001 → M002 (hard).** M002's resolver unification consumes M001's mapping; doing M002
  first would duplicate the map a second time.
- **M001 → M003 (soft).** Independent work, same crate boundary.
- **M002 → M004 (hard).** The three editor operations are only worth wiring once a denial is
  reported honestly; otherwise a user pressing the key sees `ServerFailed` for a timeout.
- **M005, M006 (soft).** Neither changes behaviour a user can observe on a healthy server.

Operational: M001 and M002 both edit `crates/egglsp`; run them in sequence, not concurrently.

## 7. Milestones

### M001 — One language-to-server authority (invariant)

Objective: the mapping is derived from the definitions, and the four dead ends plus the Swift
mismatch cannot recur. Work: delete the hand-written body in favour of
`find_server_for_language`; decide the three definitions (D1); add the missing `sass` language
to the CSS definition; replace the count-only test with a two-direction parity test. Exit: a
test proves every detected language resolves to an existing definition and every definition is
reachable from a declared language, and it fails on an injected rename.

### M002 — Honest read status (capability/correctness)

Objective: a restart race, a timeout and a capacity refusal are three different answers, and
the two error folds are total. Work: extend `LspReadDenial` with retryable and capacity
variants (D2); make `read_operation_error` total over the error variants; stop mapping
`Other` onto `InitializationCancelled`; unify server resolution so reads use the M001 mapping
and not only the extension. Exit: one test per error variant asserting the denial it produces,
and a `Dockerfile` read that resolves or reports an honest non-ambiguous status.

### M003 — Single service identity (infrastructure)

Objective: no production path constructs an LSP service from an empty config. Work: replace
the fallback with a typed refusal consistent with the constrained branch (D3); audit every
`LspService::new_arc` call site; record which runtime mode shares which service. Exit: a test
asserts the LSP tools are disabled, not silently re-homed, when no service is threaded, and a
guard or test confines `new_arc` construction to the daemon and to tests.

### M004 — Editor parity for three served operations (capability)

Scope: `Declaration`, `DocumentHighlight` and `SignatureHelp` are defined in the protocol and
served by the daemon, but no TUI request site exists; `SignatureHelp` even has a renderer that
nothing populates. Wire the gestures (D4) or record a decision that they are intentionally
model-only. Exit: either a keybinding and a recorded frame per operation, or a recorded
disposition naming the omission.

**Recorded disposition (2026-11-28, D4).** `Declaration`, `DocumentHighlight` and
`SignatureHelp` are **intentionally model-only**. They are served by the daemon and reachable
through the `lsp_read` tool, which is where a model consumes them; the TUI gets no keybinding
for any of the three. The reason is not effort — it is that the terminal has no render surface
for the result. A declaration list and a highlight set are editor affordances over a live
buffer; this frontend shows a transcript, so a binding would have to invent a second
presentation for a projection nothing else in the TUI consumes, and a second request site for
an operation whose single caller is already correct.

The other half of D4 follows and is the only code this milestone carries: the `SignatureHelp`
**renderer is removed**, because no producer populates it. The match arms that format a
`SignatureHelp` payload in the editor component and in the editor command exist to render
something no code path can construct — a renderer with no producer is a claim about a
capability, not the capability. Removing it is the honest end state; the protocol variant and
the daemon's handling of it stay, since the model still reads it.

**Landed (2026-11-29).** Both renderer sites are gone: the 38-line `SignatureHelp` arm in
`crates/codegg-tui/src/components/editor.rs` and the counting arm in
`crates/codegg-tui/src/commands/editor.rs::lsp_result_count`. The enclosing payload match has no
wildcard, so the variant is still *named* — as an empty arm grouped with `SemanticTokens` and
`UnsupportedCapability`, carrying a comment that records the model-only disposition. That is the
code's answer to the plan's stop condition S2, and it is preferable to a `_` arm because the
adjacent comment records a deliberate no-wildcard decision: a new payload must not be able to
slip through unrendered. `lsp.selected_index` stays; nine other render sites and the diagnostic
and code-action paths use it.

The milestone's planned behavioural test (WP3 — `lsp_read` still returns a `SignatureHelp`
payload through the fake-LSP harness) was **not produced**, and the plan's premise for it was
wrong: `crates/egglsp/src/test_support.rs` answers only `textDocument/publishDiagnostics`, and
`crates/egglsp-test-server/src/main.rs` is a four-line shim over it, so no harness serves the
operation. Adding a handler is an `egglsp` change, which §5 excludes. The "protocol, daemon and
tool untouched" half of the acceptance criteria is proven instead by an empty
`git diff --stat cf2edc632 -- src/core/daemon_lsp.rs src/tool/lsp.rs
crates/codegg-protocol/src/lsp.rs crates/egglsp src/core`.

Exit for this milestone is therefore the recorded disposition above plus that removal. No
keybinding is added and no frame is recorded, because no gesture is being introduced.

### M005 — Resolution cost (polish)

Scope: `ensure_server_binary` scans PATH before checking the cache, on every client start,
with no memoization; `existing_client_keys_for_root` clones the whole client map per read;
`detect_language` is case-sensitive and knows only two filenames. Exit: a measured before/after
for a cold start and a steady-state read, with the measurement recorded rather than asserted.

**Resolved (2026-11-28).** PATH stays ahead of the downloaded-binary cache. Reversing the
order is the one way to make the first lookup skip its scan, and it would select a different
binary whenever both locations hold one — a behaviour change a cost milestone has no standing
to make. So the scan is memoized rather than skipped: the per-command PATH result is cached
against the observed `PATH` value, which removes the per-client-start rescan the scope named
while keeping selection identical. Recorded outcome: steady-state binary resolution
176.522 µs/call → 7.881 µs/call, root-key filtering 229.812 µs → 134.806 µs per read, and
`detect_language` ASCII-case-insensitive with Dockerfile/Makefile declared in a table instead
of a chain of comparisons. The cold samples did **not** improve (2.26 ms before, 16–22 ms
after) and that is recorded as measured, not explained away: the samples were taken while
three sibling workers were compiling in the same worktree, so they measure the machine at
least as much as the code, and no claim either way is made from them.

### M006 — Qualification breadth (polish, deferred)

Scope: 34 of 39 definitions have no compatibility profile, so they carry no readiness policy,
no restart policy and no recorded limitations. Adding profiles is a qualification exercise per
server, not a code edit, and it needs real-server evidence this workstream cannot produce on a
network-free CI. Deferred until servers are named for support.

## 8. Cross-cutting requirements

No storage, migration or wire-format change. `LspReadDenial` is an internal daemon enum; if a
variant is surfaced through the protocol, the DTO change is additive and older clients keep
their existing behaviour. Security: denials must stay non-enumerable — the message contract in
`LspReadDenial::message` deliberately makes an absent workspace indistinguishable from a denied
one, and new variants must follow it. No variant may name a project, principal or path.

## 9. Verification strategy

Focused: `cargo test -p egglsp`, then the root `core_daemon` family and `cargo test -p
codegg-tui --test tui_render`. Guards: `scripts/verify.sh quick`. M001 and M002 add property
tests that fail on an injected defect, not tests that restate the table.

## 10. Risks and decision points

D1–D4 were accepted by the owner on 2026-11-28, each as the recommended option. They are no
longer open; a milestone may proceed without asking again.

- **D1 — the three missing definitions — ACCEPTED.** Add `lemminx`, `cmake-language-server`
  and `makefile-language-server` as definitions. Rejected: deleting the three languages from
  detection, which trades a working capability for three table entries.
- **D2 — denial taxonomy — ACCEPTED.** Add explicit `LspReadDenial` variants. Rejected: a
  `retryable` flag on `ServerFailed`, which keeps the message contract but discards the reason
  a caller needs ("starting" and "timed out" suggest different actions).
- **D3 — missing service — ACCEPTED.** Refuse the tools. Rejected: keeping the local service
  and documenting a second process pool, which is the silent second authority the closed
  roadmap forbids.
- **D4 — editor gestures for M004 — ACCEPTED: model-only.** The three operations are recorded
  as intentionally model-only, and the `SignatureHelp` renderer with no producer is removed
  rather than left in place.
- Risk: M001's projection changes which server answers a language. Diff the old and new
  mapping before landing and record every intentional change; the measured diff today is 5.

## 11. Completion definition

1. The mapping is derived, not duplicated, and a parity test fails on an injected rename.
2. `read_operation_error` and the `SharedInitError` fold are total over their inputs, with one
   test per variant.
3. No production path constructs an LSP service from an empty config.
4. The three unserved operations have either a gesture or a recorded disposition.
5. `scripts/verify.sh quick` green.
6. Windows, live-server default and the model surface are recorded as deferred, not silently
   done.

## 12. Milestone status

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| M001 one language-to-server authority | closing | `plans/implementation/daemon-lsp-corrective/001-one-language-server-authority.md` | — | — |
| M002 honest read status | closing | `plans/implementation/daemon-lsp-corrective/002-honest-read-status.md` | — | M001 |
| M003 single service identity | closing | `plans/implementation/daemon-lsp-corrective/003-single-service-identity.md` | — | — |
| M004 editor parity for three operations | closing — renderer removed; the planned payload test was not producible | `plans/implementation/daemon-lsp-corrective/004-signature-help-renderer-removal.md` | — | D4 model-only |
| M005 resolution cost | closing | — (no separate plan; the work was measured on M001's surface) | — | — |
| M006 qualification breadth | deferred — deliberately **unplanned** | — (a plan would be a qualification exercise, not a code handoff) | — | named support targets |

M001–M003 and M005 have landed and are **closing**; none is `closed`, because no
`plans/closure/daemon-lsp-corrective/00N-status.md` exists and a landed commit is not closure
evidence. The mapping is now derived over 42 definitions, the denial taxonomy and both status
folds are total, the second-service fallback is replaced by a refusal, and resolution cost fell
from 176.5 µs to 7.9 µs per PATH call with the per-read client-map clone cut from 229.8 µs to
134.8 µs (cold samples recorded as unimproved and unattributed — concurrent builds shared the
machine). M004's producer-less `SignatureHelp` renderer is removed by
`plans/implementation/daemon-lsp-corrective/004-signature-help-renderer-removal.md`, so all five
landed milestones are `closing`; what M004 still lacks is its closure record, and its WP3
payload test was not producible. Hosted CI was not run for this worktree, so local
`scripts/verify.sh quick` green at `01cdd599f` is local evidence.
