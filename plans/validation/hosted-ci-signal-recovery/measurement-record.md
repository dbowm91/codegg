# Hosted CI Signal Recovery — Measurement Record

Status: recorded 2026-11-30; after side filled 2026-12-01 from the completed run set of `ba3462d22`;
§4.2 added 2026-12-01 from the later push that reshaped two of the nine lanes.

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

One push at `ba3462d22` on `feat/auto-20261128-eff72923-reconcile-main` — the **last** commit on the
branch, and a `docs(plans)` one; the last source commit is `c7f28b773`. It started **exactly nine**
workflows, and no retired workflow was requested.

| Lane | Run id | Conclusion | Duration |
|---|---|---|---|
| `CI` | `46534026565` | **success** | 1349 s |
| Linux M004 process and IPC | `46534026607` | failure | 2010 s |
| Windows process launcher | `46534026803` | **success** | 1432 s |
| Desktop E2E | `46534026619` | failure | 1190 s |
| Linux C006 protected mount | `46534026556` | **success** | 359 s |
| Windows native probe contract | `46534026590` | **success** | 373 s |
| Linux sandbox grants | `46534026819` | **success** | 350 s |
| Shared checkout macOS | `46534026605` | **success** | 319 s |
| Linux Git object CoW | `46534026588` | **success** | 229 s |

Workflow files after the change: **9**. Per-push request: **7 611 s ≈ 2.1 h**. Seven of nine green.

`CI`'s `Workspace tests` step ran 859 s (`23:17:45Z`→`23:32:04Z`) and clippy 129 s, against the before
side's 1179 s and 261 s. That is **one sample** and is not claimed as an effect: the before figures are
means over seventeen runs on a different host population, and the predecessor line already recorded
that hosted host-speed dispersion is the same order as the effects measured on these lanes.

The two failures are the ones this line does not own, and both are recorded elsewhere:

- **Linux M004** — the two contained-PTY members, unchanged in character; §4.1 states what the new
  evidence adds.
- **Desktop E2E** — `tests::production_tui_and_desktop_adapters_share_one_live_lsp_service` panicked at
  `apps/desktop/src-tauri/src/lib.rs:1712` with `opening a Rust document must warm the configured
  fixture server` (119 passed, 1 failed). The same test and message failed on this branch before this
  line began, and main's run `46478456148` fails the same job and step. Test-level identity with main
  is **unverified** because main's log body could not be retrieved.

Both lanes were reshaped *after* this measurement: the desktop lane no longer runs that test suite,
and M004 lost a duplicated step. §4.2 holds the shape to read as current; this section stays exactly
as measured.

### 4.1 What the M004 run settles

`46534026607` adds a fact the earlier run could not give:

```text
restricted user namespaces unexpectedly started a constrained PTY:
InteractiveProcessCreated { command: "/usr/bin/python3", state: "running", child_pid: Some(3597), ... }
```

The `_fails_closed_` member fails in **0.18 s**, and the log settles what that means: the restricted
job verifies `user.max_user_namespaces` reads **0** before the tests, and the runner's `bwrap` is mode
`755 0` — not setuid — in the sibling job that records it. Under those facts a launch cannot have
obtained a user namespace, yet the create returned `InteractiveProcessCreated` with a child pid. So
either the PTY route does not require a user namespace (its "constrained" claim is then weaker than
the member assumes) or it spawns before containment is established.
`ProductionLinuxLaunchAdapter::plan` (`crates/codegg-sandbox/src/linux_launch.rs:205-240`) checks
trusted bubblewrap, Landlock and seccomp and never `probe_user_namespace_creation` (`:441-449`),
which its own doc comment makes diagnostic-only, so a host that cannot create user namespaces still
plans `ProtectedProcessIsolation`. The refusal is **late, not absent** — a product finding, not a
false test premise. The sibling job shows the same shape from the other side: with AppArmor relaxed
and userns permitted, the contained target still never wrote its marker in 15 s. Both halves need a
Linux host. **No deadline was widened here.**

**The set to read durations from is the last push, and this record learnt that the hard way.** The
runs of `c7f28b773` were still executing when this section was first written, and the `docs(plans)`
push that followed **cancelled** them: the lane groups use `cancel-in-progress: true`, so a later push
supersedes an in-flight run set. `46533177200` (Windows process launcher) is recorded as `cancelled`
for exactly that reason. The table above is taken from `ba3462d22`, the last push, after its own set
finished — not from the first push after the change.

Three consequences, all stated rather than worked around:

- a reader must take the run list of the **last** push on the branch, never the first one after a code
  change; the ids in this section are that set;
- a docs-only push cancels qualification lanes that were already running. That is a real property of
  the current concurrency configuration and is recorded here as **Low** — it wastes the runner time
  already spent, and it means a measurement must be taken on the last push, not the first one after a
  code change;
- the measured push is a documentation commit, and it still requested all nine lanes. That is `ci.yml`
  keeping its `plans/**` filter (I1), and it is why the after-side set is comparable to the before-side
  set even though no source file changed in that commit.

### 4.2 The lane set changed again after this measurement

Two of the nine lanes were reshaped after §4's set, by the follow-up directives that acted on this
line's recommendations rather than by its own milestones. §4's table stays exactly as measured; this
is the shape to read as current, taken from the next complete push (`925ff5dee`).

| Lane | Commits | New shape | Run | Conclusion | Duration |
|---|---|---|---|---|---|
| Desktop E2E | `a480e75f3`, `925ff5dee` | compile-and-lint gate only | `46590280230` | **success** | 596 s |
| Linux M004 | `16a43c9c3` | one duplicated step removed | `46590280221` | failure | 1437 s |

That push started the same **nine** lanes: **7 223 s ≈ 2.0 h**, **eight of nine green**, against
§4's 7 611 s and seven of nine.

**Desktop E2E is green because the failing check stopped running, not because it was fixed.** The
inherited red was `tests::production_tui_and_desktop_adapters_share_one_live_lsp_service` in the
host **test suite**, which the reduced gate does not run at all. The 596 s is the cost of the smaller
gate — 280 s root daemon build, 205 s host lint, 26 s Tauri system dependencies, 22 s renderer, 21 s
rust-cache save, 1 s each for the boundary guard and the formatting check — not an improvement claim
about the desktop product. The reduction's *first* attempt failed in 49 s (`46586093242`) because
`ripgrep` was dropped from the apt list together with `xvfb`, and the boundary guard greps with
`rg`; `925ff5dee` restores the package. Per-step detail is in `architecture/desktop.md`
§"The hosted lane is reduced while the desktop is paused (2026-12-01)", together with why the
renderer phase had to stay.

**Linux M004 is red on the same two members, in the same shape.** The restricted-userns member still
returns `InteractiveProcessCreated` with a live `child_pid` and fails in **0.19 s** (§4.1 recorded
0.18 s), and the process-ipc member still times out waiting for the contained target and its
descendant, panicking with `Elapsed(())` after 15.14 s. The step `16a43c9c3` removed duplicated
`linux-c006-native.yml`'s protected-mount suite — green as `46534026556` in §4's set — so it was a
removal, not a fix, and neither finding in §4.1 is softened by the narrower lane. **No deadline was
widened and no assertion was relaxed.**

`CI` on this push ran 1284 s of workspace tests and 200 s of clippy against §4's 859 s and 129 s, on
a push that changed only workflows and documents. The two samples differ by half on effectively the
same code, which is the dispersion §4 and §6 warned about, measured a second time — and the reason
neither sample is quoted as an effect of the change.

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
- The after-side durations are a **single push** (`ba3462d22`), not a distribution. The before side is
  a mean over seventeen runs. The two are not the same statistic.
- Local `scripts/verify.sh quick` passes are local, not hosted.
