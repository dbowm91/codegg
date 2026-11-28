# Agent Context Discovery Corrective M004 — A Record Format That Round-Trips

Status: draft — not ready for handoff
Repository baseline: `77f32ebed072dcbd58ae9981c7983eb50494a538`

Source roadmap: `plans/subsystems/agent-context-discovery-surface-corrective-addendum.md#m004`
Long-term requirements: `plans/000-long-term-specification.md` §§24, 26, 29
Applicable ADRs: none. §14 names the stop conditions.
Primary class: invariant

## 1. Objective

Make every record survive a save and reload byte for byte, for arbitrary content, by adding a
format version and an explicit content length, parsing with bounds checks that cannot panic,
and escaping values symmetrically on write and read.

## 2. Why this milestone is ready

It is confined to the codec in one module, changes no caller's contract, and needs no
identity, authority or runtime decision. Legacy files must stay readable, which the current
parser already attempts; this milestone makes that attempt total.

## 3. Current implementation evidence

- A record is written as `---`, a small block of `key: value` lines, `---`, the raw content,
  then a blank line. Records are concatenated with no separator other than the blank line.
- The reader finds the next `\n\n---\n` to decide where a record's content ends. Content that
  itself contains a blank line followed by `---` therefore ends the record early, and the
  remainder is dropped. `/memory-remember` and `/memory-forget` accept arbitrary text, and
  consolidation stores matched text, so this is reachable without hand-editing.
- The reader slices `content[frontmatter_end + 5..]`, assuming a fifth byte after the
  four-byte `\n---` match. A file ending exactly at the closing delimiter panics. The same
  slice expression was reproduced with a standalone `rustc` program: start byte index 25 is
  out of bounds for a string of length 24.
- Titles are written with `{:?}` and read with `trim_matches('"')`, so an embedded quote or
  escape does not round-trip.
- The content is `.trim()`ed on read, so significant leading or trailing whitespace is lost.
- `save` writes a synced temporary file and renames it, but does not sync the parent
  directory, so the rename itself is not durable across a crash on POSIX filesystems.

## 4. Invariants that must not regress

1. A record's content is preserved exactly, including leading and trailing whitespace, blank
   lines, `---` lines, quotes, CRLF and non-UTF-8-boundary-adjacent characters.
2. The reader never panics on any byte sequence that can exist in a file, including a
   truncated file, a file ending at a delimiter, and a file with a higher format version.
3. The format remains human-readable Markdown. Content is not encoded into an opaque blob.
4. A legacy record with no version and no length remains readable.
5. One unreadable file does not prevent the other namespaces from loading.
6. Record boundaries are determined by data the writer emitted, not by scanning for a
   sequence the content might contain.

## 5. Scope

In: the writer, the reader, the escaping pair, the file bound, the directory sync, and the
tests. Out: the store root (M005), the effective-list filter and supersede semantics (M002),
the prompt (M003), authorization (M006).

## 6. Required production changes

**Record header.** Every record gains two fields:

```
format_version: 1
content_bytes: <exact byte length of the content that follows>
```

**Writer.** Serialize the content, compute its byte length, emit the header, then exactly that
many bytes, then the blank-line separator. Escape `title` and `uri` through one
`escape_frontmatter_value`, which escapes backslash, quote, carriage return, newline and
control characters, and always quotes the value.

**Reader.**

- Parse the header. If `content_bytes` is present, take exactly that many bytes with
  `str::get`; verify the next bytes are the separator or end of file. If they are not, treat
  the record as unreadable and skip it with a diagnostic rather than guessing.
- If `content_bytes` is absent, use the legacy delimiter scan, but every slice goes through
  `get` and a missing range ends the scan instead of panicking. This is the only path that
  ever scans for a delimiter.
- Parse `title` and `uri` through the matching `unescape_frontmatter_value`.
- Do not `.trim()` the content. Strip only the separator newlines the writer added.
- A `format_version` greater than the supported maximum skips the record with a diagnostic;
  it is never parsed as version 1.

**Bounds and durability.** Refuse to load a file larger than `MAX_FILE_BYTES` (4 MiB) with a
diagnostic naming the path, and continue with the other files. After the rename in `save`,
open the namespace directory and `sync_all` it so the rename is durable.

## 7. Ordered work packages

**WP1 — escaping pair.** Accept: title and uri round-trip quotes, backslashes, newlines and
unicode; an empty title stays `None`.

**WP2 — header and writer.** Accept: a saved record carries the version and the exact byte
count; the count matches the content for multibyte content.

**WP3 — reader.** Accept: every case in §10 loads; the two panic cases load without panic.

**WP4 — legacy and bounds.** Accept: a pre-change file loads; a 5 MiB file is skipped with a
diagnostic while its siblings load.

## 8. Failure, cancellation, restart semantics

A truncated write leaves the previous file intact because the write is a synced temporary file
plus rename. A crash between rename and directory sync may lose the rename; the directory sync
closes that window. A record that fails to parse is skipped, never silently replaced, and the
skip is counted for diagnostics.

## 9. Compatibility and migration

Legacy records remain readable and are rewritten with the header on the next save. No record
is moved or deleted. A downgrade to a build without this milestone parses the new header
fields as unknown keys and therefore reads the content up to the first legacy delimiter —
acceptable for a pre-release format, and the reason the version field is written first.

## 10. Required tests

- Property test over generated content: empty, one byte, 4 KiB, unicode, CRLF, leading and
  trailing whitespace, a blank line followed by `---`, a line that is exactly `---`, content
  ending in `---` with no newline.
- Regression: the two reproduced panic inputs load as records.
- Legacy: a file written in the old format loads and then saves with the new header.
- Escape round-trip: title and uri with quotes, backslashes and newlines.
- Bounds: a file over `MAX_FILE_BYTES` is skipped while a sibling loads.
- Version: an unsupported version is skipped, not misparsed.

## 11. Required verification commands

```bash
cargo test -p codegg-core -- memory
cargo test -p codegg --test agent_loop -- memory
scripts/verify.sh scoped
scripts/verify.sh quick
```

## 12. Documentation updates

`architecture/memory.md`: document the header fields, the legacy path, the file bound and the
durability sequence. State that a record's boundary is declared, never inferred, for files
written by this build.

## 13. Acceptance criteria (externally observable)

1. A memory whose content contains a blank line and `---` survives a reload intact.
2. A file ending exactly at the closing delimiter loads without panicking.
3. A title containing a quote and a newline survives a reload.
4. A pre-change file loads, and its next save carries the version and byte count.
5. A 5 MiB file is skipped with a diagnostic and does not stop other namespaces loading.

## 14. Stop conditions

- Stop if preserving human readability and exact round-tripping cannot both hold without a
  format the owner has not approved. Report the tradeoff; do not silently base64 the content.
- Stop if a legacy file cannot be distinguished from a corrupted one without deleting data.
- Stop if the directory sync is not available on a supported platform; report the platform
  rather than claiming durability.

## 15. Closure evidence required

- The property test and the two panic-input regressions, with observed output.
- A before/after sample file with two records, one containing a delimiter.
- `scripts/verify.sh quick` green.

## 16. Handoff notes

The delimiter bug and the panic are the same defect seen twice: the reader infers a boundary
from content. Adding a length is the fix; making the scan defensive is the safety net for
files this build did not write. Do not implement only one of them.
