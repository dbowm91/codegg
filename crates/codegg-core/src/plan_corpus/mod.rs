//! Pure addressing and section resolution for the per-project planning corpus.
//!
//! Anchors use an explicit trailing `{#id}` suffix when present; otherwise the
//! slug is formed by lowercasing Unicode alphanumeric characters, dropping
//! punctuation, and replacing whitespace runs with one hyphen. Leading section
//! numbers are retained. Digest input is the resolved section, including its
//! heading and nested content, with CRLF converted to LF, trailing whitespace
//! removed from each line, and trailing blank lines dropped. This normalization
//! is a persistent contract: changing it invalidates stored section digests.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

pub const MAX_CORPUS_DOC_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_RESOLVED_SECTION_LINES: usize = 400;
pub const MAX_INLINE_SECTION_LINES: usize = 60;
pub const MAX_PLAN_ANCHOR_CHARS: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanAddress {
    pub doc: String,
    pub anchor: String,
}

impl PlanAddress {
    pub fn new(doc: impl Into<String>, anchor: impl Into<String>) -> Result<Self, ResolveError> {
        let address = Self {
            doc: doc.into(),
            anchor: anchor.into(),
        };
        address.validate()?;
        Ok(address)
    }

    pub fn validate(&self) -> Result<(), ResolveError> {
        let path = self.doc.as_str();
        if path.is_empty()
            || !path.ends_with(".md")
            || path.starts_with('/')
            || path.contains('\\')
            || path.contains(':')
            || path.chars().any(char::is_control)
            || path
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == "..")
        {
            return Err(ResolveError::InvalidDocumentPath(self.doc.clone()));
        }
        if self.anchor.is_empty()
            || self.anchor.chars().count() > MAX_PLAN_ANCHOR_CHARS
            || self.anchor.chars().any(char::is_control)
        {
            return Err(ResolveError::InvalidAnchor(self.anchor.clone()));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedSection {
    pub title: String,
    pub start_line: usize,
    pub end_line: usize,
    pub digest: String,
    /// False above 60 lines. The resolver never returns the section body.
    pub inline_allowed: bool,
}

impl ResolvedSection {
    pub fn line_count(&self) -> usize {
        self.end_line
            .saturating_sub(self.start_line)
            .saturating_add(1)
    }
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ResolveError {
    #[error("invalid corpus document path: {0}")]
    InvalidDocumentPath(String),
    #[error("invalid section anchor: {0}")]
    InvalidAnchor(String),
    #[error("corpus document exceeds {max} bytes (got {actual})")]
    DocumentTooLarge { max: usize, actual: usize },
    #[error("section anchor not found: {0}")]
    MissingAnchor(String),
    #[error("section anchor is ambiguous: {0}")]
    AmbiguousAnchor(String),
    #[error("resolved section exceeds {max} lines (got {actual})")]
    SectionTooLarge { max: usize, actual: usize },
}

#[derive(Debug)]
struct Heading {
    level: usize,
    title: String,
    anchor: String,
    line_index: usize,
}

/// Resolve a document address into its inclusive line range and normalized digest.
///
/// This function is deliberately I/O-free. Callers must validate the document
/// path against the corpus root before supplying document bytes.
pub fn resolve_section(
    document: &str,
    address: &PlanAddress,
) -> Result<ResolvedSection, ResolveError> {
    address.validate()?;
    let actual = document.len();
    if actual > MAX_CORPUS_DOC_BYTES {
        return Err(ResolveError::DocumentTooLarge {
            max: MAX_CORPUS_DOC_BYTES,
            actual,
        });
    }

    let normalized_newlines = document.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized_newlines.lines().collect();
    let headings = headings(&lines);
    let matches: Vec<usize> = headings
        .iter()
        .enumerate()
        .filter_map(|(index, heading)| (heading.anchor == address.anchor).then_some(index))
        .collect();
    match matches.as_slice() {
        [] => return Err(ResolveError::MissingAnchor(address.anchor.clone())),
        [_, _, ..] => return Err(ResolveError::AmbiguousAnchor(address.anchor.clone())),
        [index] => {
            let heading = &headings[*index];
            let end_exclusive = headings
                .iter()
                .skip(index + 1)
                .find(|next| next.level <= heading.level)
                .map_or(lines.len(), |next| next.line_index);
            let range = &lines[heading.line_index..end_exclusive];
            if range.len() > MAX_RESOLVED_SECTION_LINES {
                return Err(ResolveError::SectionTooLarge {
                    max: MAX_RESOLVED_SECTION_LINES,
                    actual: range.len(),
                });
            }
            let body = normalize_section(range);
            let digest = digest8(body.as_bytes());
            let start_line = heading.line_index + 1;
            let end_line = end_exclusive.max(heading.line_index + 1);
            let line_count = end_line - start_line + 1;
            Ok(ResolvedSection {
                title: heading.title.clone(),
                start_line,
                end_line,
                digest,
                inline_allowed: line_count <= MAX_INLINE_SECTION_LINES,
            })
        }
    }
}

fn headings(lines: &[&str]) -> Vec<Heading> {
    lines
        .iter()
        .enumerate()
        .filter_map(|(line_index, line)| parse_heading(line, line_index))
        .collect()
}

fn parse_heading(line: &str, line_index: usize) -> Option<Heading> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let level = trimmed.chars().take_while(|ch| *ch == '#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let rest = &trimmed[level..];
    if !rest.chars().next().is_some_and(char::is_whitespace) {
        return None;
    }
    let raw_title = rest.trim();
    let without_closing_hashes = raw_title.trim_end_matches('#');
    let raw_title = if without_closing_hashes
        .chars()
        .next_back()
        .is_some_and(char::is_whitespace)
    {
        without_closing_hashes.trim_end()
    } else {
        raw_title
    };
    let (title, explicit_anchor) = split_explicit_id(raw_title);
    let title = title.trim().to_string();
    let anchor = explicit_anchor.unwrap_or_else(|| slug(&title));
    (!anchor.is_empty()).then_some(Heading {
        level,
        title,
        anchor,
        line_index,
    })
}

fn split_explicit_id(title: &str) -> (&str, Option<String>) {
    let Some(open) = title.rfind("{#") else {
        return (title, None);
    };
    let Some(id) = title[open + 2..].strip_suffix('}') else {
        return (title, None);
    };
    if id.is_empty()
        || id.chars().any(char::is_whitespace)
        || (open > 0
            && !title[..open]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace))
    {
        return (title, None);
    }
    (title[..open].trim_end(), Some(id.to_string()))
}

fn slug(title: &str) -> String {
    let mut out = String::new();
    let mut pending_separator = false;
    for ch in title.chars().flat_map(char::to_lowercase) {
        if ch.is_alphanumeric() {
            if pending_separator && !out.is_empty() {
                out.push('-');
            }
            pending_separator = false;
            out.push(ch);
        } else if ch.is_whitespace() {
            pending_separator = true;
        }
    }
    out
}

fn normalize_section(lines: &[&str]) -> String {
    let mut normalized: Vec<&str> = lines
        .iter()
        .map(|line| line.trim_end_matches(char::is_whitespace))
        .collect();
    while normalized.last().is_some_and(|line| line.is_empty()) {
        normalized.pop();
    }
    normalized.join("\n")
}

fn digest8(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest[..4]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(doc: &str, anchor: &str) -> PlanAddress {
        PlanAddress::new(doc, anchor).expect("valid address")
    }

    #[test]
    fn numbered_heading_slug_retains_number_and_collapses_spaces() {
        let resolved = resolve_section(
            "# 2. Install, Configure!\nbody\n",
            &address("plan.md", "2-install-configure"),
        )
        .expect("resolve slug");
        assert_eq!(resolved.title, "2. Install, Configure!");
        assert_eq!((resolved.start_line, resolved.end_line), (1, 2));
    }

    #[test]
    fn explicit_id_overrides_heading_slug_and_is_removed_from_title() {
        let resolved = resolve_section(
            "## Stable Name {#setup-v2}\nbody\n",
            &address("plan.md", "setup-v2"),
        )
        .expect("explicit id resolves");
        assert_eq!(resolved.title, "Stable Name");
        assert!(matches!(
            resolve_section(
                "## Stable Name {#setup-v2}\n",
                &address("plan.md", "stable-name")
            ),
            Err(ResolveError::MissingAnchor(_))
        ));
    }

    #[test]
    fn duplicate_slug_is_ambiguous_instead_of_first_match() {
        let error = resolve_section("# Repeat\nA\n# Repeat\nB\n", &address("plan.md", "repeat"))
            .expect_err("duplicate headings refuse");
        assert_eq!(error, ResolveError::AmbiguousAnchor("repeat".into()));
    }

    #[test]
    fn missing_heading_is_typed() {
        assert_eq!(
            resolve_section("# Existing\n", &address("plan.md", "missing")),
            Err(ResolveError::MissingAnchor("missing".into()))
        );
    }

    #[test]
    fn section_digest_normalizes_crlf_trailing_space_and_trailing_blank_lines() {
        let first = resolve_section(
            "# First\r\nbody  \r\n  \r\n\r\n# Next\r\n",
            &address("plan.md", "first"),
        )
        .expect("resolve CRLF");
        let second = resolve_section("# First\nbody\n# Next\n", &address("plan.md", "first"))
            .expect("resolve LF");
        assert_eq!(first.digest, second.digest);
    }

    #[test]
    fn re_reading_unchanged_section_keeps_digest_stable() {
        let source = "# Plan\nintro\n## Step\nbody\n";
        let first = resolve_section(source, &address("plan.md", "step")).unwrap();
        let reread = resolve_section(source, &address("plan.md", "step")).unwrap();
        assert_eq!(first.digest, reread.digest);
    }

    #[test]
    fn editing_a_different_section_preserves_this_sections_digest() {
        let before = "# Plan\n## A\na body\n## B\nb body\n";
        let after = "# Plan\n## A\na body changed\n## B\nb body\n";
        let address = address("plan.md", "b");
        let before_b = resolve_section(before, &address).unwrap();
        let after_b = resolve_section(after, &address).unwrap();
        assert_eq!(before_b.digest, after_b.digest);
        let whole_file_before = digest8(before.as_bytes());
        let whole_file_after = digest8(after.as_bytes());
        assert_ne!(whole_file_before, whole_file_after);
    }

    #[test]
    fn empty_section_resolves_to_its_heading_line() {
        let section = resolve_section("# Plan\n## Empty\n## Next\n", &address("plan.md", "empty"))
            .expect("empty section");
        assert_eq!((section.start_line, section.end_line), (2, 2));
        assert_eq!(section.line_count(), 1);
    }

    #[test]
    fn address_rejects_absolute_traversal_and_non_markdown_paths() {
        for path in [
            "/plan.md",
            "../plan.md",
            "docs/../plan.md",
            "plan.txt",
            "docs\\plan.md",
        ] {
            assert!(
                PlanAddress::new(path, "section").is_err(),
                "accepted {path}"
            );
        }
    }

    #[test]
    fn section_over_400_lines_refuses_and_300_line_section_is_not_inlineable() {
        let short = format!("# Large\n{}", "line\n".repeat(299));
        let resolved = resolve_section(&short, &address("plan.md", "large")).unwrap();
        assert_eq!(resolved.line_count(), 300);
        assert!(!resolved.inline_allowed);

        let long = format!("# Too Large\n{}", "line\n".repeat(400));
        assert!(matches!(
            resolve_section(&long, &address("plan.md", "too-large")),
            Err(ResolveError::SectionTooLarge {
                max: 400,
                actual: 401
            })
        ));
    }

    #[test]
    fn document_byte_limit_is_enforced_before_parsing() {
        let source = "x".repeat(MAX_CORPUS_DOC_BYTES + 1);
        assert!(matches!(
            resolve_section(&source, &address("plan.md", "x")),
            Err(ResolveError::DocumentTooLarge {
                max: MAX_CORPUS_DOC_BYTES,
                ..
            })
        ));
    }
}
