# M001 — The composer's Enter contract: implemented, awaiting owner acceptance

Status: **implemented — awaiting owner acceptance.** Branch `feat/auto-20261128-eff72923`,
commit `ae0e4058e`. Not self-closed: the owner accepts this line or rejects it.

## Requirement-to-evidence matrix

- **An exact name runs its own command even when a second identity shares its prefix.**
  `exact_slash_candidate` (`crates/codegg-tui/src/app/mod.rs`, beside
  `slash_segment_order`) answers the candidate a filtered level names exactly: the
  canonical name first, then a candidate whose identity declares the typed spelling as
  an alias. `handle_slash_enter` selects it *ahead of* the `candidates.len() > 1` guard,
  so the group-versus-form decision below still decides narrow-or-run. Tests in
  `app/slash_completion_tests.rs`: `an_exact_name_selects_its_own_identity_despite_a_shared_prefix`
  (five rows), `an_exact_alias_selects_the_identity_that_declares_it` (`/model` →
  `models`), `an_exact_name_dispatches_its_own_dialog_from_the_composer` (`/models` →
  `DialogType::Model`; `/connect` → `Connect`), `an_exact_argument_required_name_reaches_its_own_hint`.
- **An argument-required form reaches its hint and leaves no popup over the composer.**
  `finish_slash_resolution`'s hint arm now clears `show_completions`; the popup-clear
  assertion was added to the existing hint test rather than left implicit.
- **A progress note is not a dispatch.** The exact-match arm selects the node; whether
  the bare spelling runs or narrows is still decided by `declares_form()`.

## Stop condition checked, not fired

The plan's stop condition is "an alias equals another identity's canonical name". The
catalog was parsed to check it: 90 identities at M001, zero collisions. The six
spellings the plan named as blocked (`/agent`, `/connect`, `/models`, `/stop`, `/task`,
`/test`) all resolve to their own identity after the change.

## Finding recorded, not fixed (out of scope)

`/agent` is an *argument-required* form, so Enter reaches its hint rather than the agent
dialog: the dialog is not reachable from the composer with no argument. That is a
property of the form's declaration, not of Enter resolution, and changing it is a
catalog decision this milestone was not asked to make.

## Commands run

```
cargo test -p codegg-tui --lib                     # 3353 passed, 1 ignored
python3 scripts/check_command_catalog_ownership.py # clean
python3 scripts/check_test_assertion_quality.py    # pass
python3 scripts/check_test_duplication.py          # pass
cargo fmt --all && git diff --check                # clean
```

`scripts/verify.sh quick` was **not** run for this milestone at the time it landed; it is
covered by the M004 pass that runs it across M001–M004.
