# Acceptance and Usability Corrective Addendum

Status: active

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
  `/connect` keyboard filtering (`C`). Each is user-visible and needs a live run.
- **Invariant** — a connection name addresses exactly one connection; a
  reasoning label the panel paints is the label the footer paints.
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
| A001 | capability | Connection addressing, re-keying and the panel/`/connect` conformance items of the acceptance document |

## 6. Verification strategy

Every capability item is proven on a live lane against an authorized model
(`deepseek-v4.1-flash`, or another free model) with frames recorded under
`/Users/davidbowman/projects/screenshots/`, plus the focused suites and the
guards the change touches. `scripts/verify.sh full` is the repository gate.

## 7. Completion definition

A001's acceptance criteria are met and its closure record is accepted.
