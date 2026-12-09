# Acceptance and Usability Corrective Addendum

Status: closed

Long-term references:
- `plans/000-long-term-specification.md` (user-visible surfaces, provider identity)
- `plans/001-terminology-and-domain-model.md` (provider connection identity)

Related ADRs:
- None required. The provider-connection identity model and the reasoning-control
  contract are already decided; this pass makes the existing decisions reachable
  from the surfaces the acceptance document names.

## 1. Purpose and ownership boundary

The acceptance document `current_issues.md` names six critical usability
defects, four provential live proofs and four closure-evidence conditions.
Several of its items are already closed by earlier milestones; what remains is
the part that needs production change plus the part that needs a recorded live
run. This addendum owns the production half: connection addressing, the Session
panel's conformance to its references, and the `/connect` filter. It does not
own the closure-evidence conditions, which stay with
`plans/subsystems/closure-evidence-completion-corrective-addendum.md` (E008–E011)
and are executed from that subsystem.

## 2. Work classification

- **Capability** — connection addressing (`A`), Session panel conformance (`B`),
  `/connect` keyboard filtering (`C`), rotation survival (`A003`) and the connection
  surface's truthfulness (`A004`). Each is user-visible and needs a live run.
- **Invariant** — a connection name addresses exactly one connection; a rotation
  under a name never moves that connection's endpoint; a reasoning label the
  panel paints is the label the footer paints.
- **Polish** — the panel's cache write column, once a sample exists to show.

## 3. Non-goals

- No new provider protocol, no schema migration, no change to
  `Provider::id()` as implementation identity.
- No redesign of the Session panel's section inventory beyond the duplicate
  header the acceptance document names.
- The credential-bound screenshot-to-model description stays unclaimed.

## 4. Current state

Recorded by the acceptance audit at `7a55ed6d4`; each item's evidence is in
the milestone plan's §3 rather than repeated here.

## 5. Milestones

| Milestone | Class | Goal |
|---|---|---|
| A001 | capability | Connection addressing, re-keying and the panel/`/connect` conformance items of the acceptance document. B, C and D landed; A is carried to A002 |
| A002 | capability | `<kind>:<name>/<model>` names one connection on every surface, and two active connections of one kind are both live in one process |
| A003 | capability | A re-key under an existing name leaves the sessions that pinned it able to run, and a rotation that cannot be followed refuses by name |
| A004 | capability | The connection surface is true: no escape debris in the notice, the connection named in `/models` and in refusals |

## 6. Verification strategy

Every capability item is proven on a live lane against an authorized model
(`deepseek-v4.1-flash`, or another free model) with frames recorded under
`/Users/davidbowman/projects/screenshots/`, plus the focused suites and the
guards the change touches. `scripts/verify.sh full` is the repository gate.

## 7. Completion definition

A001's criteria that A002 carries are met, and A001–A004 each have an accepted closure record.
A001 does not close on its own: its criteria 1 and 2 are discharged by A002.

## 8. Milestone status

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| A001 | closed | `plans/implementation/acceptance-usability-corrective/001-remaining-acceptance-items.md` | `plans/closure/acceptance-usability-corrective/001-status.md` | none — criteria 1 and 2 discharged by A002 |
| A002 | closed | `plans/implementation/acceptance-usability-corrective/002-qualified-model-addressing.md` | `plans/closure/acceptance-usability-corrective/002-status.md` | none |
| A003 | closed | `plans/implementation/acceptance-usability-corrective/003-rotation-survival.md` | `plans/closure/acceptance-usability-corrective/003-status.md` | none — the in-place-update clause has no production caller and is recorded |
| A004 | conditionally closed | `plans/implementation/acceptance-usability-corrective/004-connection-surface-truthfulness.md` | `plans/closure/acceptance-usability-corrective/004-status.md` | criterion 4's naming clause for a **missing** row: it is refused by id, and closing it needs a durable name or an amended criterion |

One lane discharged the live evidence for all three capabilities:
`plans/closure/acceptance-usability-corrective/receipts/a2a3a4-lane-20261209T095008Z/receipt.json`
— 29 assertions, 0 failed, 9 frames at 150x45 and 240x45.
