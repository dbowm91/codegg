---
name: toast
description: CodeGG's TUI toast policy and the procedure for adding or removing notification sites
version: 1.0.0
tags:
  - toast
  - notifications
  - tui
---

# Toast Notification Skill

Use this skill when adding or retiring a TUI toast; `architecture/tui.md` owns eligibility, exclusions, and the closed class.

## Change a toast site

1. Check the event against the closed class in `architecture/tui.md`; if it does not fit, log it or use a persistent surface, not a toast. Command output and usage open the persistent `InfoDialog` (`App::open_info_dialog`/`App::show_short_or_info`), not a toast.
2. Add or change the toast site, then run `python3 scripts/check_toast_disposition.py --write --decisions <file>` with `{"new":[...],"transitions":[...]}`: `new` holds reviewed alert sites (`path`, `symbol`, `constructor`, `disposition: "alert"`, `rule`); `transitions` re-disposes an existing production site to `alert` or retires it to `removed` with non-empty `messages` recording what went. Never hand-edit `docs/toast-disposition.toml`.
3. Run `python3 scripts/check_toast_disposition.py --self-test`, then the checks below.

A live production disposition must be `alert`; `test` is test code; `removed` is a zero-count tombstone with `messages` and a `rule` naming the surface that carries it. The writer refreshes counts and message expressions, drops stale entries, and refuses tombstone mutation or resurrection, retiring a live site, and re-disposing a stale site to `alert`.

## Eligibility rules

- A prompt confirmation belongs on the surface that owns the state (composer badge/placeholder/hint, dialog line), not a toast; retire the toast to a tombstone naming that surface.
- Alert copy states its condition: drop guidance, key and usage tails; keep only value enumeration and the documented `/doctor` diagnostic pointer.
- Cross-session attention renders from one recorded `alert` site in the receiving frontend, gated at render time, and never duplicates the origin session's local path.

## Checks

```bash
python3 scripts/check_toast_disposition.py
python3 scripts/check_first_party_skills.py
```

## See Also

- `architecture/tui.md` — authoritative TUI contract
- `docs/toast-disposition.toml` — toast-site disposition manifest
- `scripts/check_toast_disposition.py` — guard and manifest writer

## Source verification

Verified 2026-12-18 against `architecture/tui.md`, `docs/tui.md`, `docs/toast-disposition.toml`, `scripts/check_toast_disposition.py`, and `crates/codegg-tui/src/app/modal.rs`.
