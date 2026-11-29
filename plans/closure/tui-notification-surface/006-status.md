# TUI Notification Surface — Milestone 006 — Closure Status

Status: **closed with one recorded deviation; one owner decision outstanding**

Source implementation plan:

- `plans/implementation/tui-notification-surface/006-constrain-the-toast-constructor-set.md`

Source subsystem roadmap:

- `plans/subsystems/tui-notification-surface-roadmap.md`

Repository baseline: `a9a291e43`

Implementation: **working tree, uncommitted**. No commit hash is claimed.

## 1. Executive finding

The constructors were not narrowed, because the measurement refused the premise. `info` survives,
with its class documented on the constructor and the echo rule enforced by the manifest instead of by
the constructor set. That is the plan's own stop condition, taken deliberately — see §2.

Everything else the milestone asked for is delivered: each surviving constructor states the class it
may express and the rule-2 obligation, no level was added, the guard records the allowed constructor
set, and the component's tests are untouched.

## 2. Work package A — the surviving set, by constructor

Measured from `docs/toast-disposition.toml` (live entries only; 329 tombstones excluded):

| Constructor | Entries | Calls | Dispositions |
|---|---|---|---|
| `error` | 119 | 212 | alert |
| `warning` | 137 | 227 | alert |
| `info` | 38 | **56** | alert 31, result 3, repeated 4 |
| `success` | 6 | 9 | alert |
| `add` | 4 | 8 | alert |
| **total** | **304** | **512** | |

`info` is the deviation. The plan expected it to disappear, because every `info` site the original
audit classified was class A, C, E or F. The triage disagreed on **56 surviving calls**: they are
refusals that explain why a verb did nothing ("Language server is not ready"), neutral completions,
and next-step lines. Forty-nine of the 56 answer rule 1 — the operator may miss them — and none is an
echo.

## 3. Work package B — what was delivered instead of the narrowing

The plan's stop condition reads: *"a surviving site legitimately needs `info` — report the site and
let the owner decide between «this is really a warning» and «this should not be a toast»"*. Both
answers are wrong for these sites at once: relabelling a neutral completion as `warning` would tell
the operator that a refusal occurred when it did not, and deleting it would remove the only
explanation some keys give. So the constructors stay, and each one now carries its contract:

| Constructor | The class it may express (`crates/codegg-tui/src/components/toast.rs`) |
|---|---|
| `add` | the funnel every level goes through; a site building a `Toast` directly owes rules 1 and 2 |
| `info` | a missable outcome that is neither failure nor success — the refusal that explains why a key did nothing, a neutral completion, the next step a verb produced. Never an echo (rule 4), never a copy of what the surface already renders (rule 3) |
| `success` | an asynchronous completion the operator may have navigated away from — a connection, publication, plugin or credential rotation that finished while they were reading something else. Not the acknowledgement of a press whose effect is already on screen |
| `warning` | the alert class for a condition the operator may have to act on: a refused request, a state that blocks the verb, an event that changed the ground under the turn |
| `error` | the alert class for a failure the operator must see and may have to report: a request that did not take effect, a daemon error, a permission or authority refusal |

`success` was re-examined against its own stop condition ("keep it only for a completion the
operator has navigated away from"). The nine surviving calls are exactly that shape: plugin enable,
disable and remove completions, an asset refresh, and `TuiCommand` completions. Kept, documented,
reported.

## 4. Work package C — the guard's schema

`docs/toast-disposition.toml` declares `allowed-constructors = ["add", "error", "info", "success",
"warning"]`. A site that calls a constructor outside that set fails
`scripts/check_toast_disposition.py`; the `not allowed` self-test case injects one and proves the
guard rejects it. The set is the *delivered* one, so the manifest and the code cannot disagree about
what a toast may be built from.

## 5. Requirement-to-evidence matrix (plan §13)

| Requirement | Evidence | Result |
|---|---|---|
| `ToastManager` exposes no constructor that can express a direct-action echo | The echo class is empty in the manifest: **0 `echo` entries**, and every `echo`/`duplicate` site is a tombstone. Enforced by the manifest, not by the constructor set | **deviation, recorded** |
| Every surviving constructor's doc comment names its class and the I2 obligation | `components/toast.rs`, 35 added lines, **0 deleted**; each of `add`, `info`, `success`, `warning`, `error` states its class and rule 2 | pass |
| No level was added; `ToastLevel`'s four values and `label()` are unchanged | `git diff` on `components/toast.rs` is additive only; no `ToastLevel` variant or `label()` arm changed | pass |
| The toast component's tests assert the same properties, with no assertion deleted | diffstat: 35 insertions, 0 deletions — no test line touched | pass |
| The guard fails on an unrecorded constructor and passes on the delivered set | `--self-test ok (14 cases)`, including `not allowed` and `unrecorded site` | pass |
| `scripts/verify.sh quick` exits 0 | **exit 0** — `Quick verification passed.` | pass |

## 6. Tests, guards and outcomes

| Command | Outcome |
|---|---|
| `python3 scripts/check_toast_disposition.py` | `ok: 512 site(s) across 53 file(s), 633 entr(ies)` |
| `python3 scripts/check_toast_disposition.py --self-test` | `ok (14 cases)`: clean tree, unrecorded site, stale entry, count mismatch, string literal, line-continued string, comment, (split call), unknown schema version, unknown disposition, empty rule, constructor not allowed, removed site is back, tombstone accepted, production site recorded as `test` |
| `cargo test -p codegg-tui --lib --locked` | 3,357 passed, 0 failed, 1 ignored |
| `scripts/verify.sh quick` | **exit 0** — `Quick verification passed.` (the eight `tui_render` failures and the `command_catalog_m007d` failure are pre-existing and outside `quick`; see `002-004-status.md` §3.2) |

## 7. Migration and compatibility

None. No constructor was removed, so no external or internal consumer changed; `ToastLevel`, its
`label()` and the duration table are untouched. The only addition is prose in doc comments and one
manifest key (`allowed-constructors`), both read at build time only.

## 8. Documentation

- `crates/codegg-tui/src/components/toast.rs` — the five constructor contracts (the primary record).
- `docs/toast-disposition.toml` — the `CONSTRUCTORS` header states the allowed set and the measured
  deviation, so a reader of the manifest learns why `info` is still there.
- `architecture/tui.md` — "The notification surface" carries the same measured deviation.

## 9. Known limitations

- **The echo rule is a manifest invariant, not a compile-time one.** The plan wanted a constructor
  set that makes an echo impossible to write. The delivered invariant is stronger in coverage
  (every emitting site is enumerated) and weaker in enforcement (a new `info` call compiles and must
  be dispositioned, where a removed constructor would not compile). The guard is the backstop and it
  runs in `quick` and in CI.
- The narrowing can be revisited the moment the 56 `info` calls find homes on persistent surfaces: if
  a later milestone routes them, `info` becomes removable and this record's §2 table becomes the
  checklist.

## 10. Findings

**F5 — medium, open, owner decision required.** The 56 surviving `info` calls are the one question
this milestone could not settle mechanically: each is either "this is really a warning" or "this
should not be a toast", and both answers are wrong for most of them. The decision belongs to the owner
of the operator surface, and it is stated in §2 rather than buried.

**F2 (from `002-004-status.md`) applies here too**: the milestone's edits were prose plus one manifest
key, so it introduced no clippy finding of its own.

## 11. Recommendation

**Closed**, with the `info` deviation recorded and F5 open as an owner decision. The roadmap's §11
completion definition is met on every point the workstream controls: the manifest enumerates every
emitting site with a recorded disposition and the guard is green in `quick` and CI; classes A, B, E
and F have no remaining toast; class C has no repeated literal without a recorded reason; class D
remains, each with a second surface; `/toast` opens the retained history; and a new emitting site
fails the guard until someone records its disposition.
