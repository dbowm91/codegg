# Planning-corpus and remote-workspace ADR identity migration

Date: 2026-11-29

Source branch snapshot: `feat/auto-20261128-eff72923` at
`352b378de` — the merge that reconciled this line with its upstream lane

Upstream snapshot: `origin/feat/auto-20261126-cae46b00` at
`af1632350b3feb3f2cce991ebc7ba329213472aa`

Common base: `77f32ebed072dcbd58ae9981c7983eb50494a538`

## Identity mapping

| Decision | Original identity | Canonical identity | Disposition |
|---|---|---|---|
| Remote workspace target identity and node execution boundary | ADR-0067 | ADR-0072 | Renumbered; accepted 2026-11-28 |
| SSH transport trust and host configuration surface | ADR-0068 | ADR-0073 | Renumbered; accepted 2026-11-28 |
| Planning corpus authority and delegated assignment mediation | ADR-0069 | ADR-0074 | Renumbered; accepted 2026-11-28 |
| Trusted Git staging authority under a certified configuration surface | ADR-0070 | ADR-0075 | Renumbered; accepted 2026-11-29 |
| Managed repository creation on the trusted Git route | ADR-0071 | ADR-0076 | Renumbered; accepted 2026-11-29 |
| Advisor consultation is a bounded second-model read | ADR-0067 | ADR-0067 | Upstream allocation retained |
| Agent roster axes are declared and enforced | ADR-0068 | ADR-0068 | Upstream allocation retained |
| Verification authority is classification-bound execution | ADR-0069 | ADR-0069 | Upstream allocation retained |
| Advisor consultation is guidance-gated | ADR-0070 | ADR-0070 | Upstream allocation retained |

The merge produced two active records for each of ADR-0067 through ADR-0070. The upstream lane's
allocations are published on the remote; this line's were not. `plans/adrs/README.md` states the
rule both earlier migrations followed — the published allocation keeps its number, and the
displaced decision renumbers, with its substance, status and acceptance date unchanged. This
line's five records therefore take the next free identities, ADR-0072 through ADR-0076,
preserving their relative order. `README.md` records ADR-0077 as the next free number.

## Provenance and change boundary

The exact pre-migration records are archived under
`plans/archive/planning-corpus-adr-id-aliases/`, one file per original identity:

| Original record | Source blob | SHA-256 |
|---|---|---|
| `ADR-0067-remote-workspace-target-identity-and-node-execution-boundary.md` | `e57978b04edc13d979224db83dfd94456a26f25c` | `c61eefc8c3d1f85a5d9b818dfc651da00a36e0e49f011b9ba994890a88de60cf` |
| `ADR-0068-ssh-transport-trust-and-host-configuration-surface.md` | `6adad442388430d8e59aab048482fbf8e0744eb3` | `d846166d639f2906d1785e33a9ce0e0bbd7d2ee467786a5a85401525127a4d24` |
| `ADR-0069-planning-corpus-authority-and-delegated-assignment.md` | `1bc8eea6a4488e81ca3149aa111cdcd47d470361` | `a5c7499170f20dd681f938f1c4d0ce83e0b9ffab52ec1e4f06e8eb1df5d2cfb4` |
| `ADR-0070-trusted-git-staging-authority-under-a-certified-configuration-surface.md` | `14fce6924da15b9dc3af0d7cc7603713ad72ee5f` | `527c22b162ba4e972fcfbb433192176538a6061c7bcd784ec6a88c0c3428ff87` |
| `ADR-0071-managed-repository-creation-on-the-trusted-git-route.md` | `b68a9713a2cd52e67ac8191959edb40bcb83c903` | `7df424e636171b16f314a5b96df654e6d3f101882fb27b703592bf753c06a521` |

The active records under `plans/adrs/ADR-0072-` through `ADR-0076-` carry the same decision,
status and acceptance dates; only the identifier in the title and the inbound references moved.
The closure records that cite them — `plans/closure/remote-workspace/R001-status.md`,
`plans/closure/planning-corpus/P001-status.md`, `004-status.md` and `005-status.md` — the
roadmaps, the implementation plans, `plans/003-planning-process.md`, the linked-instructions
research note and the registry's rows now name the canonical identities. No evidence, acceptance
condition or closure decision changed.

The archived aliases are provenance, not active allocations: `plans/adrs/README.md` "Naming"
rules them out, and `scripts/check_adr_integrity.py` reads only `plans/adrs/`, so an archived
alias cannot satisfy an inbound reference.
