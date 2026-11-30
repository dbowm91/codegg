# Hosted CI Signal Recovery — Measurement Record

Status: recorded 2026-11-30; the settled-tree durations are still running and are marked pending.

Line: `plans/subsystems/hosted-ci-signal-recovery-roadmap.md`

## 1. What is being measured, and what is not

Two different quantities were confused in the line's own opening evidence, and this record keeps
them apart:

- **The per-lane duration** of a workflow that runs. These are the numbers the "before" table holds.
- **The per-push request**, which is the sum across the lanes one push actually starts.

Retiring a dispatch-only research lane removes **no measured per-push cost**, because such a lane
rarely ran on a push. What it removes is the *possibility* that editing a plan document or a
research fixture requests Windows capacity. That is a real saving, and it is not the same saving as
a shorter job, so it is stated as avoided requests rather than as minutes.

## 2. Before (hosted)

Read from `gh run list --branch main` history at `4f46a948a`, `event == push`. Queue time measured
0 on every lane, so wall clock is run duration.

| Lane | Runs | Failures | Mean | Max |
|---|---|---|---|---|
| `CI / verify` | 17 | 6 | 1938 s | 2329 s |
| Linux M004 process and IPC | 12 | 4 | 2308 s | 2889 s |
| Windows process launcher | 8 | 1 | 1645 s | 2193 s |
| Desktop E2E | 10 | 3 | 1187 s | 1749 s |
| Shared checkout macOS | 6 | 2 | 1179 s | 1415 s |
| Windows native probe contract | 3 | 1 | 757 s | 980 s |
| Linux C006 protected mount | 2 | 0 | 551 s | 592 s |
| Linux sandbox grants | 1 | 0 | 480 s | 480 s |
| Linux Git object CoW | 1 | 0 | 202 s | 202 s |

Aggregate **≈ 9.8 ks ≈ 2.7 h** of runner time per push across those nine lanes. Workflow files at
that baseline: **18**.

`CI / verify`'s own green run `46478456032` totals 1992 s of step time: workspace tests 1179 s,
clippy 261 s, sandbox-helper build 135 s, and all ~100 guard steps ≈417 s together.

## 3. Change applied

| Milestone | Commit | Effect on the lane set |
|---|---|---|
| M001 | `1b1872391` (+ `ba4a526b3`) | none — makes two Windows lanes compile |
| M002 | `debb6b77a` | removes **8** research workflow files (18 → 10) |
| M003 | `b352ed491` | removes 1 (10 → 9); collapses one duplicated suite invocation; drops one dead branch trigger |
| M004 | `c7f28b773` | none — rewrites four timing fixtures |

## 4. After (hosted)

One push at `c7f28b773` on `feat/auto-20261128-eff72923-reconcile-main`. It started **exactly nine**
workflows, and no retired workflow was requested:

| Lane | Run id | Status at record time |
|---|---|---|
| `CI` | `46533177168` | in progress |
| Desktop E2E | `46533177174` | in progress |
| Linux C006 protected mount | `46533177165` | in progress |
| Linux Git object CoW | `46533177309` | in progress |
| Linux M004 process and IPC | `46533177178` | in progress |
| Linux sandbox grants | `46533177388` | in progress |
| Shared checkout macOS | `46533177227` | in progress |
| Windows native probe contract | `46533177107` | in progress |
| Windows process launcher | `46533177200` | in progress |

Workflow files after the change: **9**.

**Durations are pending, and this set is not the one to read them from.** The runs were still
executing when this record was written, and the subsequent `docs(plans)` push on the same branch
**cancelled** them: the lane groups use `cancel-in-progress: true`, so a later push supersedes an
in-flight run set. `46533177200` (Windows process launcher) is recorded as `cancelled` for exactly
that reason.

Two consequences, both stated rather than worked around:

- the definitive settled-tree evidence is the run set of the **final** head on the branch, which is
  the last push this line makes; a reader should take that head's run list, not `c7f28b773`'s;
- a docs-only push cancels qualification lanes that were already running. That is a real property of
  the current concurrency configuration and is recorded here as **Low** — it wastes the runner time
  already spent, and it means a measurement must be taken on the last push, not the first one after a
  code change.

## 5. What the change is expected to move, stated before the numbers arrive

- **Lane count: 18 → 9**, verified locally and by the nine-workflow run list above.
- **Per-push request: unchanged at nine lanes** for an ordinary source change. The retirement removes
  a *different* request: a `plans/implementation/windows-native-sandbox/**` or
  `research/windows-native-sandbox/**` edit no longer starts a Windows research lane.
- **Duplicate work:** one suite no longer runs twice in the launcher job. The observed second run in
  the historical case took 7 s; with a cold cache it is a test-binary run, not a rebuild.
- **`CI / verify` scope: unchanged.** It still runs the whole suite on every pull request, including a
  `plans/**`-only one. That is I1, deliberately.

## 6. Known limitations of this measurement

- The eight retired lanes had almost no push history, so **their retirement has no measured
  per-push duration saving**. Anyone quoting "2.7 h → X" must say whether X includes a lane that
  never ran on a push.
- The settled-tree durations are unverified here; §4 names the run ids that carry them.
- Local `scripts/verify.sh quick` passes are local, not hosted.
