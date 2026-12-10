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

Use this skill when adding or retiring a TUI toast. `architecture/tui.md` is the authority for eligibility, exclusions, and the closed notification class; follow that contract rather than expanding it here.

## Add a toast

1. Decide whether the event fits the closed class in `architecture/tui.md`. If it does not, do not make a toast site: record it in the log or on a persistent surface instead.
2. For an eligible event, add the toast site and a matching entry in `docs/toast-disposition.toml`, including its disposition and call count.
3. Run `python3 scripts/check_toast_disposition.py --self-test`, then run the checks below.

The manifest may only shrink. A removed site remains as a `removed` tombstone with a zero count; its `messages` must record what went and which log or persistent surface now carries the information.

## Checks

```bash
python3 scripts/check_toast_disposition.py
python3 scripts/check_first_party_skills.py
```

## See Also

- `architecture/tui.md` — authoritative TUI notification contract
- `docs/toast-disposition.toml` — toast-site disposition manifest
- `scripts/check_toast_disposition.py` — guard for recorded toast sites

## Source verification

Verified 2026-12-10 against `architecture/tui.md`, `docs/toast-disposition.toml`, and `scripts/check_toast_disposition.py`.
