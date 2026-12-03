# Hosted CI Signal Recovery M002 — Retire the Closed Windows Research Lanes

Status: closed (recommended; owner acceptance outstanding)

Milestone plan: `plans/implementation/hosted-ci-signal-recovery/002-retire-closed-windows-research-lanes.md`
Source roadmap: `plans/subsystems/hosted-ci-signal-recovery-roadmap.md`

## 1. Implementation commit

- `debb6b77a` — `ci: retire the eight closed Windows research lanes`

## 2. Requirement-to-evidence matrix

| Requirement | Evidence |
|---|---|
| The eight files are gone | `ls .github/workflows` = **10** after this commit (18 → 10) |
| Each item is closed or conditionally closed, negatively | `020` closed; `021` conditionally closed; `024` closed negative; `027` closed negative; `028` conditionally closed; `032` closed negative; `033` closed negative; `035` conditionally closed bounded negative; `036` closed bounded negative; `037` closed bounded negative/incomplete; `044` closed negative |
| No guard, script, document or survivor names them | Sweep over `scripts`, `AGENTS.md`, `architecture`, `docs`, `.github` returned **no match** |
| No survivor duplicates their suites (I2) | They run `--bin c036`, `--bin c037`, the C044 research manifest or PowerShell probes; no survivor invokes any of those |
| Nothing disappears silently (I4) | Named in the plan, the roadmap §7/§12 and `plans/registry.md` |
| Survivors unchanged | `git diff` for that commit touches only deleted workflows and three planning documents |

## 3. Tests and guards run

- `python3 scripts/check_desktop_gate_wiring.py` — pass.
- `python3 scripts/check_planning_corpus_authority.py`, `check_plan_corpus_read_authority.py`,
  `check_adr_integrity.py`, `check_comment_budget.py` — pass.
- `scripts/verify.sh quick` — **passed** (local).
- Hosted: push `c7f28b773` started **nine** workflows; none of the eight was requested.

## 4. Migration and compatibility

The hosted lane set shrinks from eighteen files to ten. Historical runs of the retired lanes remain
citable (**D4**); no closure record was edited. No runtime, protocol, storage or config change.

## 5. Security

The retired lanes produced research evidence, not product qualification. No sandbox authority,
containment claim or release gate moved; `architecture/security.md` was re-read and its
qualification statements name surviving lanes.

## 6. Documentation evidence

Roadmap §7 M002 (with the eight-file correction) and §12; two `plans/registry.md` rows plus a new
implementation-plan row. `architecture/testing.md` needed no edit: it names only surviving lanes
(`:319–321`, `:620–628`).

## 7. Known limitations

- `command-authorization-macos-compile.yml` was **not** in this set, contrary to the roadmap's original
  "nine files". It is not a Windows lane and M003 owns it; the correction is recorded in the roadmap.
- Root `Cargo.toml`/`Cargo.lock` were **kept** in the platform lanes' path filters, which the roadmap
  originally called for narrowing. A dependency change is when a platform lane should run; the
  decision and its reason are recorded rather than dropped.

## 8. Unresolved findings

None. The one open question (the macOS lane) is M003's and was decided there.

## 9. Recommendation

**closed.** The objective — no plan or research edit requests Windows research capacity — holds, and
the deletion removes no coverage a surviving lane provides.
