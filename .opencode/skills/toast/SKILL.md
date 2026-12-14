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

1. Check the event against the closed class in `architecture/tui.md`; if it does not fit, log it or use a persistent surface, not a toast.
2. Add the toast site, then run `python3 scripts/check_toast_disposition.py --write --decisions <file>`; reviewed JSON decisions (`path`, `symbol`, `constructor`, `disposition`, `rule`) cover new production sites. Never hand-edit `docs/toast-disposition.toml`.
3. Run `python3 scripts/check_toast_disposition.py --self-test`, then the checks below.

The writer preserves recorded dispositions, updates counts, and drops stale entries. A removed site stays a `removed` tombstone (count zero) whose `messages` record what went and what now carries it.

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

Verified 2026-12-14 against `architecture/tui.md`, `docs/toast-disposition.toml`, and `scripts/check_toast_disposition.py`.
