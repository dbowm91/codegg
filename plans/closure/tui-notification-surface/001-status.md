# TUI Notification Surface — Milestone 001 — Closure Status

Status: **closed**

Source implementation plan:

- `plans/implementation/tui-notification-surface/001-disposition-manifest-and-guard.md`

Source subsystem roadmap:

- `plans/subsystems/tui-notification-surface-roadmap.md`

Repository baseline: `a9a291e43`

Implementation: **working tree, uncommitted** at the time of this record. No commit hash is
claimed because none exists; this record describes the diff, not a commit.

## 1. Executive finding

The manifest and its guard are delivered, and they are the authority the rest of the workstream
was executed against. `docs/toast-disposition.toml` records every toast-emitting call site under a
`(path, symbol, constructor)` key, and `scripts/check_toast_disposition.py` fails both on a site the
manifest does not record and on an entry whose calls are gone.

The milestone's own premise did not survive its first run. The plan budgeted for 501 emitting sites,
taken from the 2026-11-29 audit. The scanner found **1,142 calls in 55 files**, in 615 keys: 641 of
those calls put `.toasts` and the level call on separate lines, which rustfmt does whenever the
receiver is long, and a single-line `grep` cannot see them. The 501 was a sample of a sample, and
every later milestone was executed against the measured surface instead — the plan's stop condition
("stop rather than degrade the guard to per-file counts") was honoured by keeping per-call
attribution and accepting a larger manifest, not by shrinking the surface to the estimate.

Two scanner defects were found by the guard disagreeing with itself across a whole file, and both
are now covered by the self-test:

1. `\\.` could not consume a backslash-newline string continuation, so quote pairing inverted and 109
   sites in one file were reported stale. The escape now spans lines (`\\[\s\S]`).
2. The message for an entry was extracted from the **blanked** text, where every string literal is
   spaces. It is now sliced from the original source while parentheses are matched on the blanked
   text, so a recorded message is the expression the code actually contains.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result |
|---|---|---|
| One entry per emitting site, keyed without line numbers | `docs/toast-disposition.toml`, 633 entries; `check_toast_disposition.py` | pass |
| Fails on an unrecorded site | self-test case *unrecorded site* | pass |
| Fails on a stale entry (calls gone) | self-test case *stale entry*; observed live 374 times when the removal milestones landed | pass |
| Count mismatch is a failure, not a lump | self-test case *count mismatch* | pass |
| A removed site that comes back fails | guard arm `removed site is back`; observed live on four keys during the M002-M004 manifest rebuild | pass |
| Production code may not be laundered as test code | guard arm *production site marked test*; the tree carries no test-dispositioned site today | pass |
| The constructor set is the guard's, not the manifest's | `CONSTRUCTORS` closed set; `allowed-constructors` may only narrow it | pass |
| A `.toasts.` inside a string literal or comment is not a site | self-test cases *string literal*, *commented-out site* | pass |
| A call split across lines is still one site | self-test case *multi-line call*; 641 of 1,142 calls are that shape | pass |
| Wired into the routine gate and CI | `scripts/verify.sh` `run_guards()`; `.github/workflows/ci.yml` | pass |
| Documented where the next agent looks | `AGENTS.md` automatic-guards bullet | pass |

## 3. Deviations

**D-M1 — the measured surface replaced the plan's estimate.** 1,142 calls / 615 keys, not 501. The
  plan's §13 ("the guard reports the same count the manifest records") is satisfied; its §3 figures
  are not, and the correction is recorded in the roadmap §4 and the research record §9 rather than
  silently reconciled.

**D-M2 — the key excludes the message.** The plan's stop condition contemplated a manifest of more
  than 700 entries if every distinct message needed its own row. Keying on `(path, symbol,
  constructor)` and treating `messages` as informational keeps a copy edit from churning the
  manifest, while `count` still makes two different messages in one symbol two calls.

**D-M3 — `removed` is a tombstone.** M002 asks that every removed site carry disposition `removed`;
  the guard asks that a non-tombstone entry match its calls exactly. A tombstone (`count = 0`) with
  the message that went satisfies both, and it fails if the call returns.

**D-M4 — the work was decomposed by file, not by milestone.** M002, M003 and M004 overlap on the
  same files, so eight file-scoped agents triaged them together and the milestone separation
  survives in the dispositions and in the closure records rather than in separate passes.

## 4. Guards and tests run

| Command | Outcome |
|---|---|
| `python3 scripts/check_toast_disposition.py` | `ok: 512 site(s) across 53 file(s), 633 entr(ies)` |
| `python3 scripts/check_toast_disposition.py --self-test` | `ok (14 cases)` |
| `python3 scripts/check_toast_disposition.py --report` | 512 rows, used to scope each triage agent |

The 512 is the surface **after** M002-M004 removed 630 calls; the guard was green at 1,141 sites
before them and at every intermediate state that compiled.

## 5. Migration and compatibility

None. The manifest is repository-local review material with no runtime consumer, no stored state and
no protocol surface. The guard reads Rust source and the manifest; nothing reads the manifest at
run time.

## 6. Documentation

- `AGENTS.md` — the automatic-guards bullet: the key shape, the two-direction failure, the
  blanking rationale with the 641/1,142 figure, and `allowed-constructors`.
- `docs/toast-disposition.toml` — the header's disposition vocabulary, the measurement note, and
  (after M006) the constructor mapping.
- `plans/subsystems/tui-notification-surface-roadmap.md` §4 — the dated measurement correction.
- `research/tui-toast-surface-audit-2026-11-29.md` §9 — the method and the 2.3x discrepancy.

## 7. Known limitations

- The key is the enclosing `fn`. A call inside a macro body or at module scope would attribute to
  the enclosing function or none; the guard fails rather than degrading if it cannot attribute a
  call, which is the plan's stated stop condition, but no such site exists in the tree today.
- `messages` are informational. The manifest therefore does not catch a message edited to say
  something a different class would allow; it catches the site, the constructor and the count.
- The guard scans `crates/codegg-tui/src` only. Integration families under `tests/` assert the
  surface and do not produce it, and `apps/desktop` is a separate workspace.

## 8. Findings

None open. The two scanner defects in §1 were found and fixed inside this milestone, each with the
self-test case that would have caught it.

## 9. Recommendation

**Closed.** The guard is the workstream's invariant: every later milestone edited this file, and
each edit is visible as a disposition or a tombstone rather than as an unreviewable diff.

