# Command Hierarchy M006 — Documentation, Guard, Parity: closure record

Status: **conditionally closed** (2026-11-29)
Base: `ca0593e81`
Plan: `plans/implementation/command-hierarchy-and-completion/006-documentation-guard-parity.md`

## 1. Result

Four properties that were described in prose are now mechanical, each proven by
an injected defect the guard rejects. The guard's self-test went from 16
injected classes to **20**, and it passes on the clean tree — which is the pair
that matters: a detector that fires on a clean tree is noise, and a detector
whose self-test never rejects is a comment.

| property | detector | self-test case |
|---|---|---|
| no off-allowlist hyphenated top-level name | `check_hyphenated_top_level_names` | *a hyphenated top-level name missing from the recorded allowlist* |
| no duplicate command path | `check_duplicate_command_paths` | *a command name colliding with another command's form path* |
| no unreachable form | `check_unreachable_forms` | *a form nested beneath an argument-required form* |
| no retired spelling that still resolves | `check_retired_spellings` | *a retired spelling restored as a catalog alias* |

    python3 scripts/check_command_catalog_ownership.py             clean
    python3 scripts/check_command_catalog_ownership.py --self-test  20/20 rejected

The guard was already wired into both `scripts/verify.sh quick` and
`.github/workflows/ci.yml`; that was verified rather than assumed, and nothing
was added.

## 2. The retirement list is the part that had to be honest about its gaps

A retired-spelling detector needs a record of what was retired, and none
existed. `docs/command-retirements.toml` now carries **57** names, each with the
milestone that retired it, derived from three closure records rather than
inferred: hierarchy M003's 23 (the twenty folded leaves plus `/plugins`,
`/skills`, `/habits`), and the consolidation workstream's folded `/lsp-*`
spellings plus the `/terminal`, `/chat`, `/memory` and `/shell` folds and the
`/fork`/`/variants` stub deletions.

**Nine deletions are deliberately missing.** The consolidation M003 record names
nine unexecutable ids it deleted but does not enumerate their spellings, so they
are omitted and the omission is stated in the manifest. A guessed retirement list
is worse than a short one: the guard would then bless a spelling nobody checked.

## 3. One detector is structural where runtime is subtler, and says so

`check_unreachable_forms` flags a declared form whose ancestor path segment is a
form that requires an argument. The runtime resolver tries an exact child
segment before falling back to argument consumption, so the prohibition is
**more conservative than reachability**: it can refuse a nested path the resolver
would in fact reach. That is the right direction for a guard — a form nobody can
reach is dead weight, and the fix is a spelling decision, not a resolver change —
but it is a judgement, and the next milestone that wants nested paths beneath an
argument-taking form will meet it.

## 4. §17: a recorded decision, not a fifth detector

Plan §17 offered a fifth detector — notice-text analysis to catch stubs worded
differently from the two literal `STUB_MARKERS` — or a recorded decision that the
marker table is the contract. **The decision was taken**, beside the constant
itself: the markers *are* the stub contract, stub wording changes require a
reviewed marker update, and arbitrary notice-text analysis is not a reliable
static detector without handler-specific semantics. Writing a detector that
re-tests the two markers it already knows is the failure mode the plan named, and
a detector built on notice phrasing would produce findings a reviewer must
adjudicate case by case — which is not a guard.

## 5. Documentation

- `architecture/command.md` gains the tree contract — a command has forms, a form
  may have segments, a group is a node that is not a form — and the dated
  **desktop parity obligation**: the desktop reads `command_tree`, holds no list
  of its own, and keeps the two levels. It states explicitly that this milestone
  does not change the desktop.
- `docs/tui.md` was **verified, not restated**. Its composer paragraph already
  matches the implementation on level-local prefix/substring filtering, wrapping
  navigation, Tab-only completion, Enter navigation versus dispatch, and the
  accepted-argument hint. Editing it would have duplicated a correct passage.

## 6. Acceptance criteria

| # | criterion | state |
|---|---|---|
| 1 | four detectors, each falsification-proven by `--self-test` | met — 20/20 |
| 2 | an off-allowlist hyphenated top-level name fails | met |
| 3 | a duplicate path, an unreachable form and a resolving retired spelling each fail | met |
| 4 | the docs state the tree contract and the composer's level behaviour | met — contract added, composer behaviour verified rather than rewritten |
| 5 | the desktop parity note is recorded and does not claim the desktop changed | met |
| 6 | `scripts/verify.sh quick` exits 0 | met, local only |

## 7. Verification

    python3 scripts/check_command_catalog_ownership.py            clean
    python3 scripts/check_command_catalog_ownership.py --self-test 20 injected classes rejected
    python3 scripts/check_frontend_action_set.py                  pass
    python3 scripts/check_comment_budget.py                       pass
    python3 scripts/command_surface_census.py --json              88 ids / 147 forms / 85 effect rows / 1 unserved
    scripts/verify.sh quick                                       pass (local)

No Rust changed, so no crate test target was run and none was needed; the
package-scoped rustfmt check was clean, and the workspace-wide gate above covers
compilation.

## 8. Dating note

The records written earlier in this workstream carry **2026-11-30**. The work was
done on **2026-11-29**, which is the date this record uses. The earlier stamps are
a day ahead rather than a different convention, and they are left as written
instead of being rewritten retroactively; every commit in the chain is dated
2026-11-29, so the discrepancy is checkable.

## 9. What this milestone did not do

- No product change: catalog, resolver, dispatcher and effect table untouched,
  catalog version stays 13.
- No fifth stub detector (§4 records the decision instead).
- No desktop change; the parity note is an obligation, not an implementation.
- No hosted CI: none has ever run for this worktree, which is why every milestone
  in this chain is `conditionally closed` rather than closed.