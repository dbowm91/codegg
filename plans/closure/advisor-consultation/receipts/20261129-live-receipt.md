# Advisor consultation — live-provider receipt (2026-11-29)

This is the live-provider receipt that `plans/closure/advisor-consultation/001-status.md` §10 and
`002-status.md` §9 recorded as **not obtained**. Their named condition was observation, not
quality: M001 asked for "a real consultation and its row", M002 for "a real status read against a
provider" and "a real advice disclosure". All three were obtained in one session on the delivered
tree. The advice's *content* is a separate question, and is stated plainly in §5.

## 1. Environment

| Item | Value |
|---|---|
| Source | branch `feat/auto-20261126-cae46b00` at `dbc8e2512`, built as `target/debug/codegg` |
| Database | the operator's `codegg.db`, already at `migration_version` 95 — equal to `STORAGE_LAYOUT_VERSION`, so the daemon swap ran **no migration** |
| Daemon | restarted onto the delivered build for the run, then restored to the installed binary |
| Advisor config | project layer `{"advisor":{"model":"opencode_go/deepseek-v4.1-flash"}}` in a scratch workspace |
| Turn model | the same `opencode_go/deepseek-v4.1-flash`, so the advisor consulted the same model on purpose |
| Driver | `tui-test` at 120x36, then 160x40 for the status capture |

The advisor provider was **not** configured before this run (`"advisor": null` in the global
config), so no live consultation could have happened earlier — which is exactly why the two
records were written as "not obtained".

## 2. The operator status (M002)

`/advisor` resolved through the provider registry and printed the four lines the delivered code
builds (`src/core/daemon_commands.rs:1025-1030`):

```
Advisor: on
Model: opencode_go/deepseek-v4.1-flash
Deadline: 300000ms
Forwarded: the entire conversation, including tool results, is sent to this advisor provider.
```

No per-turn consultation figure appears — the line M003 deleted is gone in a live read, not only in
a test. The INFO dialog clips the fourth line at its own width; the text above is the source of
record, and the dialog's visible portion is screenshot 001.

## 3. The consultations and their rows (M001, M002)

Three consultations were served in one session against the real provider. Each row rendered the
stable shape with the frontend's own elapsed time:

```
✓ advisor (3.7s) (+3 lines) expand
✓ advisor (4.3s) (+1 lines) expand
✓ advisor (5.1s) (+5 lines) expand
```

After `/expand-all` the same row reads `advisor (5.1s) collapse` and the served text becomes
visible (screenshot 004). Collapsed and expanded states are both captured, so the disclosure is
observed in both directions.

Turn counters read `↓18.5k ↑45 (18.6k)` after the second turn. The advisor's own usage is **not**
observable on this provider: a direct one-shot of the same model reports `Tokens: 0 input, 0
output`, so `account_advisor_usage` adds zero. The accounting path is exercised; the number is
zero because the provider reports none.

## 4. What the advisor actually returned

Stated plainly, because a receipt that hides this would be misleading.

- **Consultations 1 and 2 — self-referential refusals.** The forwarded conversation's last message
  was the operator's instruction to call the advisor, so the second model answered *that
  instruction* ("there's no advisor tool available in this session ... I can't do that") instead of
  advising on the work. The advisor system prompt and `tools: None` are correct
  (`src/advisor.rs:560-577`); the shape came from the prompt, not from the call path.
- **Consultation 3 — a provider tool-call echo.** The served text was `{}` followed by
  `<|DSML| calls>`, `<|DSML| invoke name="advisor">`, `</|DSML| invoke>`, `</|DSML| calls>`
  (screenshot 004). This is the artifact class ADR-0070's Context cites and M003 §8 records as a
  **separate, untouched finding**: "classifying a provider tool-call echo as a malformed response"
  remains open. The live run reproduces it on demand.
- **No model-initiated consultation was observed.** A genuine task prompt that never named the
  tool produced a normal answer and no advisor call in 24 s. The call-site contract is guidance,
  which is the accepted design (ADR-0070); it is recorded here so nobody reads this receipt as
  evidence that ordinary turns consult.

## 5. What this receipt proves, and what it does not

**Proves:** configuration resolves through the provider registry; each consultation is a real
second-model request (distinct 3.7 / 4.3 / 5.1 s round trips); the row renders with elapsed time
and a working disclosure; the operator status is truthful about model, deadline and forwarding and
carries no per-turn count.

**Does not prove:** that advice from this provider is usable; that usage is charged (the provider
reports none); that a model-initiated consultation yields substantive advice. The DSML echo is
recorded as the line's next candidate finding and is **not** claimed fixed.

## 6. Captures

| File | Shows |
|---|---|
| `001-advisor-status.svg` | `/advisor` resolved: on, model, 300000 ms deadline, forwarding disclosure |
| `002-consultation-row-3.7s.svg` | a consultation row with elapsed time and a collapsed body |
| `003-consultation-row-collapsed.svg` | a second session's row, collapsed, with the turn's own answer |
| `004-consultation-advice-expanded.svg` | the same row expanded after `/expand-all`, showing the served text |

## 7. Reproduction

```sh
# project layer that enables the advisor
mkdir -p /path/to/scratch/.codegg
printf '%s\n' '{ "advisor": { "model": "opencode_go/deepseek-v4.1-flash" } }' \
  > /path/to/scratch/.codegg/codegg.jsonc

# daemon on the build under test, launched from that workspace so the layer applies
CARGO_BUILD_JOBS=2 cargo build -p codegg-cli
codegg daemon stop
( cd /path/to/scratch && nohup /path/to/target/debug/codegg --cwd /path/to/scratch daemon start & )

# a TUI on that daemon, then /advisor, then a prompt
tui-test --session live run --cwd /path/to/scratch --cols 120 --rows 36 \
  /path/to/target/debug/codegg --yolo --sandbox workspace-write \
  -m opencode_go/deepseek-v4.1-flash
```

Close the session and restart the daemon on the installed binary afterwards.
