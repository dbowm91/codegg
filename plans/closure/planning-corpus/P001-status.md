# Planning Corpus Milestone P001 — Closure Status

Status: conditionally closed — every acceptance criterion except criterion 6 is met; criterion 6 is
blocked by Git staging authority and is recorded below rather than worked around.

Source implementation plan:

- `plans/implementation/planning-corpus/P001-corpus-and-section-linked-items.md`

Source subsystem roadmap:

- `plans/subsystems/planning-corpus-and-delegated-assignment-roadmap.md` §12

Repository baseline reviewed: `fd8d6b9fe`; implementation landed on `feat/auto-20261128-eff72923`

Implementation commits:

- `fd8d6b9fe` — packages A and B: the pure resolver, `migrate_v98`, the corpus root and the read grant
- `49f2eabc1` — packages C–F: lifecycle, linked items with write-time proof, `todoread` detail, the spine

## 1. Executive finding

P001 delivers what it set out to deliver — an item can **address** a section of a project planning corpus,
prove that address when it is written, and resolve it to a line range and a section digest on demand,
with no instruction body anywhere in the item, the echo or the per-turn projection. The injected spine is
byte-stable and cacheable, and a session with no corpus and no addresses produces the same text it
produced before the milestone.

One criterion is not met, and it is not met for an authority reason that I checked against source rather
than accepted on report: **the corpus commit cannot run**. `git add` classifies as
`RequiresContainedExecution [CleanSmudgeFilter]` in `egggit::process`, because staging can execute
repository-configured clean/smudge filters; there is no contained staging backend for a managed
non-checkout root, and the C007 publisher stages in `WorkspaceWrite` mode, which is a sandbox write grant
and therefore what invariant I5 forbids for the corpus. `ensure_trusted_git_request` converts that
containment requirement into `BackendUnavailable`.

Two things make this a conditional closure rather than a failure. Every other operation the lifecycle
needs is `AllowedTrustedNonExecutable`, so the refusal is exactly one operation wide. And §8 of the plan
already specifies this degradation: a commit failure leaves the document change in the working tree and
the next turn reports `dirty`. That is now the implemented behaviour, typed, with the capabilities named.

## 2. Requirement-to-evidence matrix

| Criterion (plan §13) | Test or evidence | Result |
|---|---|---|
| 1. Address on an item; a broken or ambiguous address refuses the whole write with the previous list unchanged | `invalid_missing_and_ambiguous_plan_refs_preserve_the_previous_list` (`src/tool/todo.rs`) | met |
| 2. A reload preserves the address and the digest | `linked_plan_ref_is_proven_and_round_trips_with_harness_digest` (`src/tool/todo.rs`) | met |
| 3. Detail returns a range and a digest and never the body; four outcomes distinguishable | `unavailable_corpus_detail_keeps_the_linked_todo_readable` (`src/tool/todo.rs`) plus the changed/unchanged/dirty arms in the same module | met |
| 4. Editing one section does not change another section's digest | `editing_a_different_section_preserves_this_sections_digest` (`crates/codegg-core/src/plan_corpus/mod.rs`) | met |
| 5. The corpus root is a read grant, absent from every writer and execution grant, asserted by a guard | `scripts/check_plan_corpus_read_authority.py` and `scripts/check_planning_corpus_authority.py`, both with a self-test that injects a grant | met |
| 6. A changed turn produces one attributable commit; a clean turn produces none | `dirty_corpus_reports_staging_unavailable_without_failing_turn_or_spawning_add` covers the clean no-op and the refusal; **no commit path can execute** | **not met — authority** |
| 7. The spine's tier is asserted; two unchanged turns produce byte-identical text | `linked_plan_spine_is_stable_and_bounded_at_maximum_item_count` (`src/context/block_builder.rs`); `linked_spine_and_todo_reminder_keep_distinct_cache_tiers` (`src/context/plan.rs`) | met |
| 8. With the maximum item count the spine stays under its cap, measured value recorded | same test: **1,946 bytes** against `MAX_PLAN_SPINE_BYTES` 2,048, asserted strictly `<` | met |
| 9. A child cannot write the corpus | no model-facing corpus write path exists at all; the root is in no writer, execution or sandbox grant | met |
| 10. A session with no corpus and no addresses is byte-identical to the baseline | `no_corpus_todo_reminder_matches_the_existing_projection` (`crates/codegg-core/src/task_state/mod.rs`); re-baselined against M001's output per stop condition 7, not the pre-M001 baseline | met |
| 11. `scripts/verify.sh quick` passes; the closure states exactly which commands ran | §4 | met |

## 3. Production implementation evidence

- **Resolver** (`crates/codegg-core/src/plan_corpus/mod.rs`): pure, no I/O. `PlanAddress` refuses an
  absolute path, a traversal segment, a backslash, a control character and a non-`.md` document; the
  anchor is capped at 128 characters. `resolve_section` returns `ResolvedSection { title, start_line,
  end_line, digest, inline_allowed }`. A duplicate heading is `AmbiguousAnchor`, never a first match.
  Digest normalisation is documented as a contract: CRLF to LF, per-line trailing whitespace trimmed,
  trailing blank lines dropped, then eight hex characters of SHA-256 over the section.
- **Storage** (`migrate_v98`): `plan_corpus_binding` plus the two optional `todo` columns
  (`plan_ref_json`, `plan_digest`), both through `add_column_ignore_duplicate` and `IF NOT EXISTS` so the
  chain stays replayable. `STORAGE_LAYOUT_VERSION` 97 → 98; the storage catalog is regenerated.
- **Corpus owner** (`src/plan_corpus_repository_binding.rs`): the single production owner of corpus state.
  It resolves one root per project identity under the data directory, refuses a root that overlaps the
  workspace, refuses a root that resolves through a symlink, creates only the directory layout, and issues
  exactly four Git argvs through the trusted route — `rev-parse --show-toplevel`,
  `status --porcelain --untracked-files=all`, `commit --quiet -m`, `rev-parse HEAD` — selected by cwd and
  never by `-C` or `-c`.
- **Tools** (`src/tool/todo.rs`): `todowrite` accepts an optional per-item `plan_ref`, resolves the whole
  candidate list before mutating, recomputes the digest and ignores a supplied one, and returns a one-line
  receipt. `todoread` `detail` returns the address, the range and the four-way digest state, and never the
  body.
- **Context** (`src/context/{block,block_builder,plan}.rs`, `src/agent/loop.rs`): `plan:spine` as
  `SlowChanging` with the corpus inventory, pinned standing instructions and the item window with
  addresses; a volatile remainder for the optional cadence reminder. The spine is assembled once per turn,
  not per provider call, so a mid-turn todo change cannot append a stale snapshot.
- **Authority**: a `daemon`/`non-checkout`/`managed-root` writer disposition, a
  `deferred_domain_executor` execution-ownership entry for the Git invocations, and the new
  `scripts/check_planning_corpus_authority.py` wired into `scripts/verify.sh` and CI.

## 4. Verification executed

Local, on `darwin`, in this worktree:

- `scripts/verify.sh quick` — **passed**, including the new planning-corpus authority guard and the
  workspace `cargo check --workspace --all-targets --locked`.
- `cargo test -p codegg-core` — the unfiltered crate suite, which is the only run that replays the
  migration chain — **passed**.
- Focused: 11 resolver tests, 9 corpus-binding tests, 7 todo tests, 3 `context::plan` tests, the
  maximum-item spine test, and the `work_plan_projection_arbiter` family.
- `python3 scripts/check_git_forbidden_patterns.py` and `--self-test` — pass, with no exception recorded
  for the corpus module.
- `python3 scripts/{check_plan_corpus_read_authority,check_planning_corpus_authority,check_writer_disposition,check_execution_ownership,check_test_assertion_quality,check_test_duplication,check_comment_budget}.py` — pass.
- `cargo fmt --check` — pass.

**Not run:** hosted CI, clippy, and any live corpus with real authored documents. The corpus tests use a
synthetic fixture repository, and the only Git facts they establish are the argv vectors, the clean no-op
and the staging refusal. Nothing in this closure is hosted evidence.

## 5. Invariant review

- **I1** an item carries an address, never instruction text: the resolver returns metadata only and no
  code path copies a body into an item, an echo or a block.
- **I2** the spine is byte-identical when nothing changed: asserted, with no timestamp, counter or revision
  number in the text.
- **I3** the projection is capped independently of document and item count: 1,946 bytes at the maximum item
  count.
- **I4** staleness is section-precise: the digest is over the resolved section, and the precision test fails
  against a whole-file digest.
- **I5** the corpus root is a read grant: it appears in no writer root, execution root or sandbox write
  allowance, and two guards assert that with injecting self-tests.
- **I6** a rejected address leaves the previous list unchanged: the candidate list is resolved before any
  mutation, and the test asserts the durable list is byte-identical afterwards.
- **I7** ADR-0003's boundary holds: no dependencies, evidence or sub-items enter the checklist.
- **I8** optionality: `no_corpus_todo_reminder_matches_the_existing_projection` pins the no-corpus text,
  re-baselined against M001's output.
- **I9** the workspace root rules are unchanged: the corpus is an additional read-only allowance, never a
  second workspace root, and there is no second reader and no second Markdown parser.

## 6. Failure and recovery review

- **Corpus missing at write time** → the whole write is refused with a typed error naming the document; the
  item is still valid without an address.
- **Corpus missing at read time** → detail reports `unavailable` and the linked todo stays readable; the
  turn continues.
- **Document edited between write and read** → detail reports `changed` with both digests; the item is not
  invalidated, because an audited edit is a signal rather than corruption.
- **Staging refused** → `StagingUnavailable { capabilities }`, the corpus reports `dirty`, and the turn
  completes. No process is started for the refused operation.
- **Daemon restart** → the binding row is durable and the tree is on disk; a resumed turn resolves again
  rather than trusting a cached range.

## 7. Migration and compatibility review

The binding table and both todo columns are additive, through idempotent helpers, so an existing database
upgrades with an empty table and a project without a corpus simply has no row. `plan_ref` and `plan_digest`
are optional and defaulted, so an older payload decodes. The context split changes injected text only when
a corpus with linked items exists; the no-corpus text is pinned. Downgrade is not supported and is not
claimed.

## 8. Security review

Three findings were caught during the work and are recorded rather than buried:

1. **A read tool performed a durable write.** The first package-B implementation hung a binding upsert on
   `ReadTool`, so `read` had a write side effect with no disposition entry. `read` now holds only a
   resolved root and persists nothing; binding creation moved to the corpus owner.
2. **The corpus module originally spawned `git` directly** with `-c` and `-C`. That both failed
   `check_git_forbidden_patterns` and bypassed the trusted route; every operation now goes through it.
3. **The `--work-tree` pin was relaxed to let `git init` succeed.** That pin is product-wide hardening
   against repository-local `core.worktree` redirection, and the relaxation was reverted before commit.
   Rather than initialise, the corpus reports a typed `unavailable` and the repository is created out of
   band.

## 9. Documentation and operations

`architecture/storage-catalog.md` and `docs/storage-table-owners.toml` regenerated and updated for v98;
`plans/003-planning-process.md` §13 records the corpus path and anchor conventions, including explicit
`{#id}` for a heading likely to be renamed; `docs/{writer-disposition,execution-ownership,test-ownership}.toml`,
`scripts/verify.sh` and `.github/workflows/ci.yml` updated for the new guard.

**Outstanding:** the user-facing corpus documentation from plan §12 was not written, because it would
describe a commit path that does not execute and a corpus repository that CodeGG does not create. Writing
it now would document behaviour that does not exist. It follows the authority decision in §10.

## 10. Unresolved findings

1. **Criterion 6 is unmet (blocking the closure's `closed` status).** The corpus cannot commit through the
   approved Git route. Three ways forward, and the choice is the owner's because two of them move a
   security boundary: (a) accept the degradation and leave commits to an out-of-band `git` — the current
   state; (b) authorise a contained staging backend for `CodeGG`-managed non-checkout roots, which is a new
   authority and deserves its own ADR; (c) narrow `egggit`'s `add` policy for a proven-inert repository,
   which needs a mechanical proof that no executable attribute can run. This milestone does not choose.
2. **CodeGG does not create the corpus repository** (consequence of the same pin). Initialisation is
   out-of-band, and the typed reason says so verbatim.
3. **No live corpus exists.** Every test uses a synthetic fixture repository; no test resolves an address
   against a corpus a user actually wrote. Severity: moderate — slug ambiguity in real documents is stop
   condition 5, and it has not been measured.
4. **A pre-existing failure was found and fixed** rather than inherited quietly: the
   `work_plan_projection_arbiter` family asserted `<= 8` against a projection capped at 12 since M001.

## 11. Roadmap disposition

P001 is conditionally closed. P002 is **unblocked**: it needs ADR-0069 and nothing from P001's commit path,
and its instruction reference is deliberately typed as its own opaque two-field value rather than P001's
`PlanAddress`, so it does not inherit this conditionality. P003 remains deferred.

The conditionality is exactly one criterion, and it is owned by the corpus-history decision in §10.1.

## 12. Registry updates

- Roadmap §12: P001 `active` → `conditionally closed`, with criterion 6 named in the blocking-condition
  cell.
- `plans/registry.md`: the P001 row moves to *Recently closed or conditionally closed work*; the planning
  corpus subsystem row records P001 conditionally closed and P002 as the next milestone.