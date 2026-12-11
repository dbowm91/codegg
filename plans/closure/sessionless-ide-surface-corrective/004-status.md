# Sessionless IDE surface corrective Milestone S004 — Closure Status

Status: closed

Source implementation plan:

- `plans/implementation/sessionless-ide-surface-corrective/004-lsp-project-scope-corrective.md`

Source subsystem roadmap:

- `plans/subsystems/sessionless-ide-surface-corrective-addendum.md` §12

Authorizing decisions:

- `plans/adrs/ADR-0088-lsp-reads-are-project-scoped.md` (accepted) — a read is a project fact
- `plans/adrs/ADR-0089-a-preview-handle-is-project-scoped.md` (accepted 2026-12-11, Option B) — the preview handle, WP-B
- `plans/adrs/ADR-0008-lsp-preview-apply-authorization-and-runtime-ownership.md` (accepted) — the apply stays a session write

Repository baseline reviewed: `ecf4ce8cb` (branch `feat/auto-20261128-eff72923`, 2026-12-11)

Implementation commits or pull requests: local commits on that branch; **nothing is pushed**.

- `20b7ef167` — WP-A: the read-delivery family finds its own fake server.
- `e335aa531` — WP-A follow-up: the comment ratchet paid by trimming the same file.
- `0d7aefdfb` — WP-C: a table-driven test proves every `/lsp` form builds a request with no session.
- `effde9620` — WP-D: five LSP descriptors move to `DirectProject` and their tests are corrected.
- `aec9e7132` — WP-E, first half: the status surfaces say what landed.
- `ecf4ce8cb` — WP-B: a preview handle belongs to the project that minted it (ADR-0089).
- this commit — WP-F: the two-frame receipt, and this record.

## 1. Executive finding

The project-scoped LSP surface is provable, tested and statusable. Six packages landed
over 17 source and plan files; the only behaviour widened is the one ADR-0089
authorized — a preview handle minted by a project read is readable by that project,
while the write that consumes it still requires a session.

Four of the seven gaps the plan recorded were proof gaps, not behaviour gaps: the
family could not run, the command family had no test of its own property, the
`ScopeKind` metadata disagreed with the runtime, and the status surfaces were behind.
Fixing a proof gap faithfully means the proof must be able to fail, so each one is
carried here with the observation that would have caught it, not only with the
assertion that now holds.

**The family runs, and it is 25 tests, not the plan's 21.** The plan's §10 and §13.1
say 21 because the count was taken while six members were unrunnable; WP-A made the
family observable and WP-B added three members, so the receipt is the real number.

**The command property is proved by injection.** Returning `NeedsSession` from the
`cache status` arm turned 37 passed into 37 passed and one failed, on the message
that names the form. The test therefore detects the arm, which is what WP-C's
acceptance asked for.

**Six LSP descriptors now read `direct_project` + `file.read`** — WP-D's five plus
WP-B's `lsp_preview_read` — while `lsp_preview_apply` stays `via_session` +
`file.modify` and the cache-clear arm stays `via_session` + `lsp.control`. The sixth
descriptor is the plan's own stated count that must not drift.

**No stop condition in §14 was triggered.** The evidence for each is in §6.

**Not claimed.** S001's live receipt and closure record, S002 and S003 remain
outstanding; this record closes S004 and nothing else. Every receipt frame is macOS.

## 2. Requirement-to-evidence matrix

| Source | Requirement | Evidence | Result |
|---|---|---|---|
| §13.1 | The read-delivery family is runnable and green | `cargo test -p codegg-tui --features lsp-test-support --test lsp_test_support` — **25 passed, 0 failed** (the plan's 21 is stale; §10) | pass |
| §13.2 | A sessionless `/lsp` form is proved by a test that fails when the arm reverts | `every_lsp_form_builds_a_project_scoped_request_without_a_session` (`src/core/daemon_commands.rs`); injection in §4 | pass |
| §13.3 | No direct-project LSP descriptor reads `ViaSession` | `lsp_cache_inspection_and_mutation_have_separate_authority` and `the_preview_read_is_the_projects_and_the_apply_is_the_sessions` (`crates/codegg-core/src/authorization/policy.rs`); `scripts/check_authorization_matrix.py` | pass |
| §13.4 | A sessionless mint is readable by its project and a foreign project is denied | `a_sessionless_preview_is_readable_by_the_project_that_minted_it`, `a_preview_read_by_an_unaffiliated_client_is_refused` (family); `the_lsp_preview_read_is_shared_by_the_project_that_minted_it` (`tests/core_daemon/m007h_daemon_read_surfaces.inc`) | pass |
| §13.5 | One `tui-test` receipt at head shows hover and `/lsp status` with no session | `s004-sessionless-lsp-20261211T1626`; `receipts/s004-hover.svg`, `receipts/s004-lsp-status.svg` (§3.4) | pass |
| §13.6 | The registry and addendum name the status truthfully, with no superseded claim | `plans/registry.md` S004 row; addendum §12 row; `check_plan_corpus_read_authority.py` and `check_planning_corpus_authority.py` green in the plain tier | pass |
| §7 WP-A | A missing fake-server binary produces one actionable message | Source: `fake_server()`'s panic names `CODEGG_LSP_TEST_SERVER` and the build command. **Not triggered by a run** — the binary was present in every green run | met by reading, not by a run |
| ADR-0089 V1 | A read with locators and no session mints a candidate the read returns for the same locators | `a_sessionless_preview_is_readable_by_the_project_that_minted_it` | pass |
| ADR-0089 V2 | The candidate is not returned to a project the caller has no grant for | `a_preview_read_by_an_unaffiliated_client_is_refused` — refused before the store | pass |
| ADR-0089 V3 | `LspPreviewApply` without a session is still refused, while the seam defers it | `the_preview_apply_still_names_a_session`; the policy test's `lsp_preview_apply` row | pass |
| ADR-0089 V4 | A caller that sends only `session_id` still resolves what it minted | The session-only assertion in `the_lsp_preview_read_is_shared_by_the_project_that_minted_it` | pass |
| ADR-0089 Security | The visibility change holds: a second session of the same project reads the handle, another project does not | The same test's four assertions — minting session, second session, session-only row, and both negatives | pass |
| §15 | The closure record carries the run, the injection, the descriptor test, the two frames, ADR-0089 as implemented, and a registry-updates section | This record, §2–§5 and §12 | pass |

## 3. Production implementation evidence

### 3.1 The protocol carries the read's locators on the read-back

`LspPreviewReadDto` (`crates/codegg-protocol/src/lsp.rs`) became `{ preview_id,
project_id, workspace_id, session_id }` with `#[serde(default)]` on the two locators,
the same two the read DTOs carry under ADR-0088. The fields are additive: a payload
written before this change deserializes unchanged.

### 3.2 The store is keyed on the project, with the session as provenance

`PreviewScope { project_id, workspace_id, session_id }` lives in
`src/core/lsp_preview_store.rs`, beside `LspPreviewStore::{register, get}`, so the
daemon cannot key an entry one way and look it up another. The store is still a
bounded `Vec` of `MAX_ENTRIES = 64` retired in insertion order: **only the match
predicate changed**. The session is recorded in the entry and is not part of the
lookup, which is what makes a second session of the same project the same reader.

### 3.3 The daemon resolves one scope, in the read's order

- `lsp_preview_scope` resolves in `lsp_read_root`'s order — exact workspace, the
  project's bound workspace, then the session row — through two new helpers,
  `workspace_project_id` and `project_workspace_id`, so the read-back cannot resolve
  a different root than the read.
- `register_preview_candidate` takes the read's locators rather than
  `request.session_id` alone, and is called from all three mint sites (format
  preview, rename preview, code actions). A scope that does not resolve mints
  nothing and warns with the preview id and the denial — never a path or content —
  because a handle the caller cannot read back is worse than no handle.
- `lsp_preview_read` refuses only an empty `preview_id`, or a request naming neither
  a locator nor a session (`LspReadDenial::IncoherentRequest`).
- `resolve_authorization_project` gained the direct arm for `LspPreviewRead`, and
  `session_id_for_request`'s arm now filters the empty session, exactly as
  `LspReadGet`'s does — an empty string is not a scope.
- `lsp_anchored_read` is untouched: the only diff around it restores its own doc
  comment, displaced while the new function was inserted above it.

### 3.4 The receipt

Identifier **`s004-sessionless-lsp-20261211T1626`**. A never-seen temporary repository
(`/tmp/codegg-s004-receipt/repo` — a `Cargo.toml` and one `src/main.rs` holding
`const VALUE: i32 = 1;`), `HOME` and `CODEGG_DAEMON_HOME` under the same temporary
root, the prebuilt `target/debug/codegg` at `ecf4ce8cb`, 130x40, driven by `tui-test`
session `s004`. **No session ever existed in that daemon home, and no product code
was changed to make either frame.**

1. Launch shows S002's trust box (the directory has no grant); `Esc` dismisses it.
   `/open src/main.rs` opens the editor, whose situational row reads
   `NOR src/main.rs   synced lsp… [project] writable`.
2. Hover: the cursor moves onto `VALUE` and `F3` opens the `LSP result` panel with
   rust-analyzer's own text — a `rust`-fenced block naming the crate (`s004`, the
   fixture's package name) and a second block carrying the item,
   `const VALUE: i32 = 1` — `receipts/s004-hover.svg`. **The `s004` in that row is the
   crate name, not a session id**: the fixture's `Cargo.toml` sets `name="s004"`, and a
   control capture of the same hover in a package named `rcpt` reads `rustrcpt` there.
   The panel pushes the hover text as one line, so the server's newlines between the
   fences do not appear.
3. `/lsp status` shows the `INFO` dialog `rust-analyzer: ready gen=1 pending=0
   documents=0` — the project's server, listed with no session —
   `receipts/s004-lsp-status.svg`.

Neither frame contains a session precondition. Both frames were re-read as text at
closure and contain exactly the strings above.

### 3.5 The proof infrastructure

`crates/codegg-tui/tests/lsp_test_support/lsp_read_delivery_m013.inc`'s `fake_server()`
now resolves `CODEGG_LSP_TEST_SERVER`, then `option_env!("CARGO_BIN_EXE_codegg-lsp-test-server")`,
then the profile directory derived from `current_exe()` (honouring `CARGO_TARGET_DIR`),
then the manifest-relative `target/{debug,release}`; a miss panics naming both ways to
provide the binary. The fixture also stopped relying on five stale premises — described
in §6.3 — none of which was fixed by weakening an assertion.

## 4. Verification executed

| Command | Result |
|---|---|
| `cargo fmt && cargo fmt --check --all` | clean |
| `cargo build -p codegg --features lsp-test-support --bin codegg-lsp-test-server` | exit 0 — the family's prerequisite, not a check of behaviour |
| `cargo test -p codegg-tui --features lsp-test-support --test lsp_test_support` | **25 passed, 0 failed** |
| `cargo test -p codegg --lib -- daemon_commands` | **39 passed, 0 failed** |
| `cargo test -p codegg --test core_daemon -- m007h_daemon_read_surfaces` | 3 passed, 0 failed |
| `cargo test -p codegg-core --lib -- lsp` | 3 passed, 0 failed |
| `cargo test -p codegg-protocol --lib -- lsp::tests` | 58 passed, 0 failed |
| `cargo test -p codegg-tui --lib -- lsp` | 77 passed, 0 failed |
| `cargo nextest run -p egglsp --lib --profile ci` | 1033 passed, 1 skipped |
| `bash scripts/verify.sh guards plain` | **148 passed, 0 failed** (87.4s) — run again at closure, after the last documentation edit |
| `python3 scripts/check_no_session_named_refusals.py --self-test` | passed |
| `python3 scripts/check_authorization_matrix.py` | all invariants verified |
| `python3 scripts/check_comment_budget.py` | passed — the overage paid by trimming comments in the same file, never by banking |
| `python3 scripts/check_first_party_skills.py` | passed |
| `python3 scripts/check_test_portfolio.py --bank` | banked at 19230 |

### 4.1 The WP-C injection

Returning `NeedsSession` from the `cache status` arm of `daemon_commands.rs` produced
**37 passed, 1 failed**, the failure being `lsp/cache status must build a request with
no session attached`. The filter then held 38 tests; WP-B later added
`the_preview_read_back_builds_without_a_session`, which is why the same filter now
holds 39. Reverting the arm is therefore what the test detects.

### 4.2 What was not run, and the extras that were

`scripts/verify.sh full` was **not** run: the owner's standing instruction for this
work is local-only, quick gates. `scripts/verify.sh quick` was not run either — the
plain guard tier plus the targeted families above are the gate this work used, and the
whole-workspace sweep is the `full` tier this work was told to skip.

§11's list is a minimum, and §14 requires an extra command to be reported. These were
reported and run beyond it, and are listed so the set is audible rather than
discovered: the fake-server `cargo build` (a prerequisite — the family cannot run from
a cold `target/`), `cargo test -p codegg --test core_daemon -- m007h_daemon_read_surfaces`
(the family the ADR-0089 visibility test lives in), `check_authorization_matrix.py`
(reads the descriptor metadata WP-D changed), `check_comment_budget.py`,
`check_first_party_skills.py`, `check_test_portfolio.py` and `cargo build -p codegg-cli
--bin codegg` (the receipt's binary).

## 5. Invariant review

| Plan §4 invariant | Evidence | Result |
|---|---|---|
| A read never starts a language server; the warm-up stays the daemon's publication | `lsp_anchored_read`'s arms are the `*_for_warm_client` entry points and its body is unchanged by this line (the one diff around it restores its doc comment); no read path gained an entry point that resolves a client | holds |
| The publication and the read resolve one root; no caller re-derives a second one | `lsp_preview_scope` **calls** `lsp_read_root`'s order through the two new helpers instead of re-deriving it; the family's reads all target one published document | holds |
| `LspPreviewApply` remains `ViaSession` + `file.modify` (ADR-0008) | `the_preview_read_is_the_projects_and_the_apply_is_the_sessions` asserts `via_session` and `file.modify` beside the read's `direct_project` and `file.read` | holds |
| A fixture that names a path must create it (`find_project_root` refuses a path that does not exist) | The family creates its workspace, its session binding and its document explicitly; the six stale premises are in §6.3 | holds |
| The refusal guard's fragments and `--self-test` stay green; a fix never removes a fragment to pass | `git diff 4c8c5bcec -- scripts/check_no_session_named_refusals.py docs/test-ownership.toml` is **empty** — no fragment removed, no family selection moved; `--self-test` passed | holds |

## 6. Failure and recovery review

### 6.1 A store miss and a denial stay one answer

An authorized caller naming an absent or evicted id receives `Ok(None)`, exactly as
before. An unauthorized caller never reaches the store: authorization resolves the
project first and refuses there, which is what
`a_preview_read_by_an_unaffiliated_client_is_refused` asserts. No distinguishable
"exists but not yours" was introduced.

### 6.2 Restart, bounds and contention

The store is still in-memory, bounded at 64 and retired in insertion order. A daemon
restart drops it, and a client naming a pre-restart id receives the same `Ok(None)` it
always did. This package adds no durability, no new lock and no new async edge: the
resolvers it added are single-row reads on the pool the read already uses.

### 6.3 The stale premises WP-A exposed, and why each was a fixture

Running the family for the first time exposed six premises that had gone stale while
the members were unrunnable. Each is a fixture correction:

1. ADR-0065's publication is awaited, not assumed `Pending`.
2. `session_project_binding` is bound through `ProjectStorage::bind_session`.
3. The fixture used a per-connection `sqlite::memory:` database; it now uses a named
   shared-cache in-memory database with `max_connections(1)`, so the daemon and the
   test see one schema.
4. `review_command` names the current `("lsp", "review file", path)` trio, not the
   retired `lsp_review_file` id.
5. The fake server is resolved without a foreign package's `CARGO_BIN_EXE_`.
6. `FormatPreview`'s scripted range matched a 27-character line with
   `character: 29`; `apply_text_edits` refuses an out-of-line range, so every format
   preview failed as `lsp_server_failed` while the server looked healthy.

### 6.4 The plan's stop conditions

| §14 condition | Not triggered because |
|---|---|
| WP-B widens `LspPreviewApply` past `ViaSession` | The descriptor is unchanged and asserted; the observed sessionless apply is refused at `authorization_scope_required` before the applier |
| WP-B replaces the bounded store with a map, or changes eviction | `MAX_ENTRIES = 64`, the `Vec`, and insertion-order retirement are untouched; only the predicate changed |
| Making the family run requires weakening `check_test_assertion_quality` or `#[ignore]` | No `#[ignore]` was added, the guard's skip exceptions are untouched, and the family went green by fixing six fixtures |
| The `/lsp` test can only pass by changing `serves_form`'s contract | `serves_form` is unchanged; the new test calls `dispatch`'s effect path directly with `session_id: None` |
| A descriptor change requires weakening an authorization test | `lsp_cache_inspection_and_mutation_have_separate_authority` had its **premise** corrected (cache status is now asserted `DirectProject`, and the clear arm `ViaSession`); the new preview test asserts both directions |
| A package's verification needs more than §11 | The extras were reported and are listed in §4.2 |

## 7. Migration and compatibility review

- **No stored data migrates.** The preview store is in-memory and bounded; nothing
  persists.
- **The DTO change is additive and optional.** `project_id` and `workspace_id` carry
  `#[serde(default)]`; a caller that sends only `session_id` — the model-facing `lsp`
  tool and every pre-change client — resolves through its session row exactly as
  before, which V4 asserts.
- **WP-D changes static metadata, not a wire shape**, and one test's premise with it.
- **WP-A changes how a test finds a binary**, not any product path.
- **The one deliberate widening** is visibility of a preview handle among callers
  authorized for the same project and workspace (ADR-0089, Security). It does not
  widen `FileRead`: such a caller can already read the file whose text the preview
  quotes. There is no rollback concern, because a restart empties the store.
- **No ADR was rewritten.** ADR-0089 was accepted before this work and is cited, not
  restated; ADR-0088 is unchanged and deliberately **not** re-stamped, because its
  facts did not change and this line did not re-check the symbols it names.

## 8. Security review

- **Authorization resolves before the store is consulted**, so the store is not an
  existence oracle. `resolve_authorization_project` matches the request variant and
  its locators; a caller cannot name a project it holds no grant for.
- **Capabilities are unchanged in kind.** The six descriptors stay `file.read`; the
  apply stays `file.modify` under `via_session`; the cache-clear arm keeps
  `lsp.control`. `scripts/check_authorization_matrix.py` verifies the matrix against
  `operation_descriptor`.
- **`preview_id` is not a secret.** It is `editor-preview-<N>` from a process-global
  counter, so isolation rests on the resolved project and workspace — never on the
  difficulty of naming an id. The id scheme is untouched.
- **The apply's digest re-verification is unchanged**, so a candidate altered in
  transit still fails rather than being applied.
- **The new warning logs the preview id and the denial only** — no path, no source
  text, no credential.
- **No secret is logged or stored by this line**, and no new network or subprocess
  surface was introduced.

## 9. Documentation and operations

- `architecture/lsp.md` — the preview-handle contract, the sixth descriptor, and a
  re-stamped `## Source verification` note.
- `architecture/authorization.md` — the `lsp_preview_read | direct_project | file.read`
  matrix row, the five WP-D rows, and a dated re-verification naming all six
  direct-project LSP descriptors.
- `.opencode/skills/lsp-ide/SKILL.md` — the read-back contract, the fake-server build
  prerequisite, the family's real run command, and a re-stamped note.
- `plans/registry.md`, the subsystem addendum's §12 milestone table, and this plan's
  `Status:` line — status only, naming this record.
- Operations: the family needs
  `cargo build -p codegg --features lsp-test-support --bin codegg-lsp-test-server`
  first. That is the only new operational step, and it is in the skill.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | The plan's §10 and §13.1 say the family is 21 tests; it is 25 | A reader comparing the plan to a run sees a mismatch | The plan's two lines are corrected in place at this commit to state the measured 25 and point here |
| low | The family cannot run from a cold `target/`: `CARGO_BIN_EXE_` is set only for the package that declares the bin | A fresh clone's first `-p codegg-tui` run fails wholesale | Documented in the skill as a prerequisite; the panic names the fix. A build-script arrangement would remove the step and is out of this milestone's scope |
| low | Every receipt frame is macOS at 130x40 in one directory | No Linux or Windows evidence for the same two actions | None required by the plan; a future receipt on another platform would extend it |
| low | `lsp_control`'s cache-clear arm and `lsp_preview_apply` still answer `NeedsSession` without a session | By design — a mutation is a session act — but a sessionless `/lsp` mutation is still a refusal | None: out of scope by §5 and owned by S001's remaining packages |
| low | The `LSP result` panel pushes the hover text as one line, so a fenced block loses its newlines and reads as one row — which is why the hover frame shows `rusts004``````rustconst VALUE: i32 = 1` instead of three lines | Cosmetic: the text is complete and verbatim, but a fenced answer is harder to read | None required here; the panel's line rendering is a separate surface from this milestone's scope |

No medium, high or critical finding remains open.

## 11. Roadmap disposition

**Milestone closed.** S004's six packages landed and every acceptance criterion in
§13 is met with the evidence above. The next work in this line — S001's remaining
packages, its live receipt and its closure record — may proceed.

State it plainly, because a closed milestone invites the wrong inference:

- **S001 is not closed.** Its LSP packages G–L are implemented; its live `tui-test`
  receipt and its closure record do not exist.
- **S002 is not unblocked by this record.** Its dependency is S001, not S004.
- **S003 is untouched.**
- `plans/closure/sessionless-ide-surface-corrective/` therefore holds **one** record,
  this one.

## 12. Registry updates

Made by this line:

- `plans/registry.md` — the S004 row reads **closed**, naming ADR-0089's commit, the
  receipt identifier and this record; the S001 row's parenthetical now records that the
  preview read joined the ADR-0088 locators under ADR-0089 (S004 WP-B), where its
  "sixth" is stated in full.
- `plans/subsystems/sessionless-ide-surface-corrective-addendum.md` — §12's S004 row
  reads closed and points at this record; the related-ADR list states ADR-0085–0089
  as accepted.
- `plans/implementation/sessionless-ide-surface-corrective/004-lsp-project-scope-corrective.md`
  — `Status:` closed, with the measured family count corrected in §10 and §13.1.

**Not** changed, and not to be inferred from any of the above: S001, S002 and S003
rows keep their own status, and no other milestone's record claims this work.

## Source verification

Verified 2026-12-11 against `ecf4ce8cb`: `LspPreviewReadDto` in
`crates/codegg-protocol/src/lsp.rs`; `PreviewScope` and `LspPreviewStore::{register,
get}` with `MAX_ENTRIES` in `src/core/lsp_preview_store.rs`; `lsp_preview_read`,
`lsp_preview_scope`, `workspace_project_id`, `project_workspace_id`,
`register_preview_candidate` and `lsp_anchored_read` in `src/core/daemon_lsp.rs`;
`resolve_authorization_project`, `session_id_for_request` and
`a_direct_project_lsp_read_resolves_without_a_session` in `src/core/daemon.rs`;
`every_lsp_form_builds_a_project_scoped_request_without_a_session` and the
`("review", "")` row in `src/core/daemon_commands.rs`; the six LSP descriptors and
`the_preview_read_is_the_projects_and_the_apply_is_the_sessions` in
`crates/codegg-core/src/authorization/policy.rs`; `validate_request_shape` and
`apply_preview` in `src/lsp/mutation.rs`; the three new family tests in
`crates/codegg-tui/tests/lsp_test_support/lsp_read_delivery_m013.inc`; and the two
frames, re-read as text at closure. Re-verify these symbols before relying on a line
number.
