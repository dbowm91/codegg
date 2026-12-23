use crop::Rope;

use crate::{DocumentError, DocumentLimits, Result, TextTransaction};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct DocumentRevision(u64);

impl DocumentRevision {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }
    pub const fn get(self) -> u64 {
        self.0
    }
}

#[derive(Clone)]
pub struct DocumentSnapshot {
    pub(crate) text: Rope,
    revision: DocumentRevision,
}

impl std::fmt::Debug for DocumentSnapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocumentSnapshot")
            .field("revision", &self.revision)
            .field("len_bytes", &self.len_bytes())
            .finish()
    }
}

impl DocumentSnapshot {
    pub fn revision(&self) -> DocumentRevision {
        self.revision
    }
    pub fn len_bytes(&self) -> usize {
        self.text.byte_len()
    }
    pub fn len_lines(&self) -> usize {
        let ends_with_newline =
            self.len_bytes() == 0 || self.byte_at(self.len_bytes() - 1) == Some(b'\n');
        self.text
            .line_len()
            .saturating_add(usize::from(ends_with_newline))
    }
    pub fn is_empty(&self) -> bool {
        self.len_bytes() == 0
    }
    pub fn is_byte_boundary(&self, offset: usize) -> bool {
        offset <= self.len_bytes() && self.text.is_char_boundary(offset)
    }

    pub fn read_bytes(&self, start: usize, end: usize) -> Result<String> {
        if start > end {
            return Err(DocumentError::ReversedRange);
        }
        if end > self.len_bytes() {
            return Err(DocumentError::OutOfBounds);
        }
        if !self.is_byte_boundary(start) || !self.is_byte_boundary(end) {
            return Err(DocumentError::InvalidBoundary);
        }
        Ok(self.text.byte_slice(start..end).to_string())
    }

    /// The bytes of `start..end`, as borrowed slices of the rope.
    ///
    /// The allocation-free counterpart of [`read_bytes`](Self::read_bytes):
    /// the slices are the rope's own leaves, borrowed for as long as the
    /// snapshot is, so a caller that only has to *read* the bytes — to hash
    /// a line, or to compare a range against a copy it already holds —
    /// allocates nothing. The range need not fall on chunk boundaries; the
    /// first and last slices are trimmed to it.
    ///
    /// The boundaries are validated exactly as [`read_bytes`] validates
    /// them, so the two accessors answer for the same ranges.
    pub fn byte_chunks<'a>(
        &'a self,
        start: usize,
        end: usize,
    ) -> Result<impl Iterator<Item = &'a [u8]> + 'a> {
        if start > end {
            return Err(DocumentError::ReversedRange);
        }
        if end > self.len_bytes() {
            return Err(DocumentError::OutOfBounds);
        }
        if !self.is_byte_boundary(start) || !self.is_byte_boundary(end) {
            return Err(DocumentError::InvalidBoundary);
        }
        Ok(self.text.byte_slice(start..end).chunks().map(str::as_bytes))
    }

    /// The byte at `offset`, or `None` past the end of the document.
    ///
    /// A single-byte read without the `String` [`read_bytes`](Self::read_bytes)
    /// allocates, for callers that walk a buffer one byte at a time. It
    /// answers for **any** in-bounds offset, including the interior of a
    /// multi-byte character — the caller that needs a character boundary
    /// asks [`is_byte_boundary`](Self::is_byte_boundary), which is a
    /// different question and a cheaper one to get wrong loudly.
    pub fn byte_at(&self, offset: usize) -> Option<u8> {
        if offset >= self.len_bytes() {
            return None;
        }
        Some(self.text.byte(offset))
    }

    pub fn line_range(&self, line: usize) -> Result<std::ops::Range<usize>> {
        if line >= self.len_lines() {
            return Err(DocumentError::InvalidPosition);
        }
        let start = self.text.byte_of_line(line);
        let end = if line + 1 > self.text.line_len() {
            self.len_bytes()
        } else {
            self.text.byte_of_line(line + 1)
        };
        Ok(start..end)
    }

    /// Maximum line-prefix bytes examined when converting a byte offset
    /// to a UTF-16 column for completion triggers. Matches the
    /// 32 KiB/line render budget: positions past this refuse visibly
    /// rather than allocating and scanning a multi-megabyte line prefix.
    pub const MAX_COMPLETION_PREFIX_BYTES: usize = 32 * 1024;

    /// Count the UTF-16 code units in `[line_start, offset)` without
    /// materializing the prefix.
    ///
    /// Iterates the rope's borrowed chunks, so work and allocation stay
    /// proportional to the capped prefix, never to the line. Fails
    /// visibly (`CompletionPrefixTooLong`) past the budget rather than
    /// sending a truncated or wrong cursor to the server. Surrogate pairs
    /// count exactly (astral chars contribute two units).
    pub fn utf16_column_bounded(&self, line_start: usize, offset: usize) -> Result<u32> {
        if line_start > offset {
            return Err(DocumentError::ReversedRange);
        }
        if offset > self.len_bytes() {
            return Err(DocumentError::OutOfBounds);
        }
        if !self.is_byte_boundary(line_start) || !self.is_byte_boundary(offset) {
            return Err(DocumentError::InvalidBoundary);
        }
        if offset - line_start > Self::MAX_COMPLETION_PREFIX_BYTES {
            return Err(DocumentError::CompletionPrefixTooLong);
        }
        let mut units: u64 = 0;
        for chunk in self.text.byte_slice(line_start..offset).chunks() {
            units += chunk.encode_utf16().count() as u64;
        }
        u32::try_from(units).map_err(|_| DocumentError::CompletionPrefixTooLong)
    }

    pub fn byte_to_position(&self, offset: usize) -> Result<crate::BytePosition> {
        if offset > self.len_bytes() {
            return Err(DocumentError::OutOfBounds);
        }
        if !self.is_byte_boundary(offset) {
            return Err(DocumentError::InvalidBoundary);
        }
        let line = self.text.line_of_byte(offset);
        Ok(crate::BytePosition {
            line,
            byte_column: offset - self.text.byte_of_line(line),
        })
    }

    pub fn position_to_byte(&self, position: crate::BytePosition) -> Result<usize> {
        if position.line >= self.len_lines() {
            return Err(DocumentError::InvalidPosition);
        }
        let range = self.line_range(position.line)?;
        let line_text = self.text.byte_slice(range.clone()).to_string();
        let content_end = line_text
            .trim_end_matches('\n')
            .trim_end_matches('\r')
            .len();
        if position.byte_column > content_end {
            return Err(DocumentError::InvalidPosition);
        }
        let offset = range.start + position.byte_column;
        if !self.is_byte_boundary(offset) {
            return Err(DocumentError::InvalidBoundary);
        }
        Ok(offset)
    }
}

impl std::fmt::Display for DocumentSnapshot {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.text.fmt(formatter)
    }
}

#[derive(Clone, Debug)]
pub struct DocumentBuffer {
    text: Rope,
    revision: DocumentRevision,
}

impl DocumentBuffer {
    pub fn new(text: impl AsRef<str>) -> Self {
        Self {
            text: Rope::from(text.as_ref()),
            revision: DocumentRevision::default(),
        }
    }
    pub fn revision(&self) -> DocumentRevision {
        self.revision
    }
    pub fn snapshot(&self) -> DocumentSnapshot {
        DocumentSnapshot {
            text: self.text.clone(),
            revision: self.revision,
        }
    }

    /// Replace the complete text while preserving monotonic revision state.
    /// Used by explicit disk reload transitions, never by disk observers.
    pub fn replace_text(&mut self, text: impl AsRef<str>) -> Result<DocumentSnapshot> {
        let next = self
            .revision
            .0
            .checked_add(1)
            .ok_or(DocumentError::RevisionExhausted)?;
        self.text = Rope::from(text.as_ref());
        self.revision = DocumentRevision::new(next);
        Ok(self.snapshot())
    }

    pub fn apply(
        &mut self,
        transaction: &TextTransaction,
        limits: DocumentLimits,
    ) -> Result<crate::AppliedTransaction> {
        transaction.validate(&self.text, limits)?;
        if transaction.edits.is_empty() {
            return Ok(crate::AppliedTransaction {
                revision: self.revision,
                snapshot: self.snapshot(),
                inverse: TextTransaction::default(),
            });
        }
        let next_revision = self
            .revision
            .0
            .checked_add(1)
            .ok_or(DocumentError::RevisionExhausted)?;
        let before = self.text.clone();
        let mut inverse = Vec::with_capacity(transaction.edits.len());
        let mut shift: isize = 0;
        for edit in &transaction.edits {
            let removed = before
                .byte_slice(edit.range.start..edit.range.end)
                .to_string();
            let post_start = edit
                .range
                .start
                .checked_add_signed(shift)
                .ok_or(DocumentError::OutOfBounds)?;
            let post_end = post_start
                .checked_add(edit.insert.len())
                .ok_or(DocumentError::OutOfBounds)?;
            inverse.push(crate::TextEdit::new(post_start..post_end, removed));
            let delta = isize::try_from(edit.insert.len())
                .map_err(|_| DocumentError::OutOfBounds)?
                - isize::try_from(edit.range.end - edit.range.start)
                    .map_err(|_| DocumentError::OutOfBounds)?;
            shift = shift.checked_add(delta).ok_or(DocumentError::OutOfBounds)?;
        }
        for edit in transaction.edits.iter().rev() {
            self.text
                .replace(edit.range.start..edit.range.end, &edit.insert);
        }
        self.revision = super::DocumentRevision::new(next_revision);
        let snapshot = self.snapshot();
        Ok(crate::AppliedTransaction {
            revision: self.revision,
            snapshot,
            inverse: TextTransaction { edits: inverse },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_count_ranges_and_positions_match_newline_edges() {
        let cases = [
            ("", vec![0..0]),
            ("abc", vec![0..3]),
            ("abc\n", vec![0..4, 4..4]),
            ("a\nbc", vec![0..2, 2..4]),
            ("a\nbc\n", vec![0..2, 2..5, 5..5]),
        ];

        for (text, expected_ranges) in cases {
            let snapshot = DocumentBuffer::new(text).snapshot();
            assert_eq!(snapshot.len_lines(), expected_ranges.len(), "{text:?}");
            for (line, expected_range) in expected_ranges.iter().enumerate() {
                let range = snapshot.line_range(line).unwrap();
                assert_eq!(&range, expected_range, "{text:?} line {line}");
                assert_eq!(
                    snapshot
                        .position_to_byte(crate::BytePosition {
                            line,
                            byte_column: 0,
                        })
                        .unwrap(),
                    range.start,
                    "{text:?} line {line} start"
                );
                let line_text = snapshot.read_bytes(range.start, range.end).unwrap();
                let content_end = line_text
                    .trim_end_matches('\n')
                    .trim_end_matches('\r')
                    .len();
                assert_eq!(
                    snapshot
                        .position_to_byte(crate::BytePosition {
                            line,
                            byte_column: content_end,
                        })
                        .unwrap(),
                    range.start + content_end,
                    "{text:?} line {line} end"
                );
            }
            assert!(snapshot.line_range(expected_ranges.len()).is_err());
            assert!(snapshot
                .position_to_byte(crate::BytePosition {
                    line: expected_ranges.len(),
                    byte_column: 0,
                })
                .is_err());
        }
    }
}
