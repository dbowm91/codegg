//! Bounded, server-free syntax highlighting for the TUI editor.
//!
//! LSP semantic tokens take precedence; bundled `syntect` provides a local
//! fallback. Its forward-only parser caches line spans and replays from the
//! first changed line, with work bounded by [`MAX_HIGHLIGHT_SCAN_LINES`].
//! Rendering requests visible rows only; source-byte limits belong to the renderer.

use std::collections::BTreeMap;
use std::fmt;
use std::hash::Hasher;
use std::ops::Range;

use crate::render_cost;
use codegg_document::DocumentSnapshot;
use once_cell::sync::OnceCell;
use ratatui::style::Color;
use std::collections::hash_map::DefaultHasher;
use syntect::easy::HighlightLines;
use syntect::highlighting::ThemeSet;
use syntect::parsing::{SyntaxReference, SyntaxSet};

/// Bundled syntax and theme sets, loaded off the render path.
///
/// ADR-0034 keeps `syntect` as the server-free highlight fallback.
pub struct HighlightAssets {
    syntax_set: SyntaxSet,
    theme_set: ThemeSet,
}

static ASSETS: OnceCell<std::sync::Arc<HighlightAssets>> = OnceCell::new();
static ASSETS_LOAD: std::sync::Once = std::sync::Once::new();

/// The loaded sets, or `None` while the background load is still running.
fn assets() -> Option<&'static std::sync::Arc<HighlightAssets>> {
    // A test asserts on spans, so it loads on its own thread rather than
    // racing the background loader the production path starts.
    #[cfg(test)]
    ensure_highlight_assets_blocking();
    ASSETS.get()
}

/// Start the one background load of the default grammar and theme sets.
///
/// Called when an editor attaches, never from the draw path. Idempotent and
/// non-blocking; a second call is a no-op. The load runs on its own OS thread
/// because it must not depend on a Tokio runtime being current (the draw path
/// has none of its own) and must not be turned into a blocking task on the
/// loop that services input.
pub fn ensure_highlight_assets() {
    ASSETS_LOAD.call_once(|| {
        std::thread::spawn(|| {
            let loaded = HighlightAssets {
                syntax_set: SyntaxSet::load_defaults_newlines(),
                theme_set: ThemeSet::load_defaults(),
            };
            let _ = ASSETS.set(std::sync::Arc::new(loaded));
        });
    });
}

/// Block until the default sets are loaded, or `timeout` passes.
///
/// Test support only, and deliberately not a frame path: production never
/// waits for the load, because a frame that waits is exactly the stall this
/// module exists to avoid. An integration test cannot see the `cfg(test)`
/// loader above (it links the library without that cfg), so it starts the
/// background load and waits here.
#[doc(hidden)]
pub fn wait_for_highlight_assets(timeout: std::time::Duration) -> bool {
    ensure_highlight_assets();
    let deadline = std::time::Instant::now() + timeout;
    while ASSETS.get().is_none() {
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    true
}

/// Wait for the one load.
///
/// Tests only: a test asserts against spans, and racing the background load
/// would make every one of those assertions a coin flip. It delegates to
/// [`wait_for_highlight_assets`] rather than loading a second copy, so there
/// is exactly one place in this file that calls the loaders.
#[cfg(test)]
fn ensure_highlight_assets_blocking() {
    assert!(
        wait_for_highlight_assets(std::time::Duration::from_secs(30)),
        "the bundled grammar sets load within the test budget"
    );
}

/// Largest document, in lines, this scanner will colour from the top.
///
/// Reaching line 5000 of a file by scrolling is routine; reaching it by
/// jumping (`G`) is the case that would force a full re-scan on one frame.
/// Past the bound the scanner refuses and the banner says highlighting is
/// off, because a visibly-unhighlighted file is a far better outcome than a
/// frame that takes a second to draw.
pub const MAX_HIGHLIGHT_SCAN_LINES: usize = 5_000;

/// Cached lines retained. Sized well above any plausible viewport so
/// scrolling within a page never re-scans, and small enough that the map
/// cannot grow without bound across a long editing session.
pub const MAX_HIGHLIGHT_CACHED_LINES: usize = 512;

/// One coloured run within a line, as a byte range relative to the line
/// start plus the foreground to paint it in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HighlightSpan {
    /// Byte range relative to the start of the line.
    pub range: Range<usize>,
    /// Theme-resolved foreground for this run.
    pub color: Color,
}

/// Path and code theme identify the grammar and palette; revision is excluded
/// so line hashes can retain unchanged spans across edits.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ScanKey {
    path: String,
    code_theme: String,
}

/// Incremental, bounded syntax highlighting state for one document.
///
/// Holds no document text: the snapshot is borrowed per call and dropped
/// with it. Every cache entry is a list of byte ranges and colors.
#[derive(Default)]
pub struct EditorHighlight {
    key: Option<ScanKey>,
    /// Forward-only parser state, valid once `scanned_to > 0`. The `'static`
    /// comes from the lazily-loaded built-in theme set, so the scanner owns
    /// no theme and cannot outlive one.
    state: Option<HighlightLines<'static>>,
    /// Number of lines consumed so far, and therefore the index of the next
    /// line the machine has not yet seen.
    scanned_to: usize,
    cache: BTreeMap<usize, Vec<HighlightSpan>>,
    /// The hash of the bytes each scanned line was produced from.
    ///
    /// The hashes say **where** the document changed rather than only that
    /// it changed, so a local edit keeps the lines above it. They are kept
    /// for every scanned line, not only for the cached ones: a line whose
    /// spans were evicted still has to be comparable.
    line_hashes: BTreeMap<usize, u64>,
    /// The revision the scan was made against.
    scanned_revision: u64,
    /// Earliest line a local edit may have touched, for the next prefix check.
    /// `None` means no trusted edit location is available; check from line 0.
    pending_edit_from: Option<usize>,
    /// Set once the document exceeds [`MAX_HIGHLIGHT_SCAN_LINES`].
    disabled: bool,
}

/// Hand-written because `syntect`'s parser state has no `Debug` and a derived
/// one would dump a scope stack on every failing assertion. What matters
/// when this is printed is *how far the scan got*, not what is inside it.
impl fmt::Debug for EditorHighlight {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EditorHighlight")
            .field("path", &self.key.as_ref().map(|key| key.path.as_str()))
            .field("scanned_to", &self.scanned_to)
            .field("cached_lines", &self.cache.len())
            .field("disabled", &self.disabled)
            .finish()
    }
}

impl EditorHighlight {
    /// Forget everything about the current document.
    ///
    /// Called when the attachment closes or switches documents, so a new
    /// file cannot inherit the previous grammar's cache.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Whether highlighting has switched itself off for this document.
    pub fn is_disabled(&self) -> bool {
        self.disabled
    }

    /// Record the earliest changed line in post-edit coordinates.
    /// Multiple edits combine at the earliest line.
    pub fn note_edit_from(&mut self, line: usize) {
        self.pending_edit_from = Some(match self.pending_edit_from {
            Some(existing) => existing.min(line),
            None => line,
        });
    }

    /// The line the next prefix check will start from, or `None` when it
    /// will fall back to the top.
    ///
    /// Read by the tests that prove an edit reaches the cache, and by
    /// nothing on the render path — hence the `cfg`: a shipped build has no
    /// use for it, and an unused accessor is dead code.
    #[cfg(test)]
    pub(crate) fn pending_edit_from(&self) -> Option<usize> {
        self.pending_edit_from
    }

    /// Coloured spans for `line`, or empty when unavailable or over the scan bound.
    /// The snapshot is borrowed; asset loading never blocks the render path.
    pub fn spans_for_line(
        &mut self,
        snapshot: &DocumentSnapshot,
        path: &str,
        code_theme: &str,
        line: usize,
    ) -> &[HighlightSpan] {
        ensure_highlight_assets();
        let same_document = self
            .key
            .as_ref()
            .is_some_and(|key| key.path == path && key.code_theme == code_theme);
        if !same_document {
            self.reset();
            self.key = Some(ScanKey {
                path: path.to_string(),
                code_theme: code_theme.to_string(),
            });
        }
        if self.disabled || line >= MAX_HIGHLIGHT_SCAN_LINES {
            self.disabled = true;
            return &[];
        }
        // Revision detects change; line hashes locate it and retain earlier spans.
        let revision = snapshot.revision().get();
        if self.state.is_some() && self.scanned_revision != revision {
            self.rebase(snapshot, path, code_theme, revision);
        }
        // Serve from cache when this row and every line before it are done.
        // The `scanned_to` check matters as much as the lookup: a cached row
        // whose predecessors have been evicted cannot be trusted, because
        // the parser state that produced it is gone.
        if self.state.is_some() && line < self.scanned_to && self.cache.contains_key(&line) {
            return &self.cache[&line];
        }
        self.rescan_to(snapshot, path, code_theme, line);
        self.cache.get(&line).map_or(&[], Vec::as_slice)
    }

    /// Recheck the scanned prefix and replay the forward-only parser from the first changed line.
    fn rebase(&mut self, snapshot: &DocumentSnapshot, path: &str, code_theme: &str, revision: u64) {
        self.scanned_revision = revision;
        // Unplaced changes have no trusted seed, so check from line 0.
        let from = self.pending_edit_from.take().unwrap_or(0);
        let Some(changed) = self.first_changed_line(snapshot, from) else {
            return;
        };
        self.cache.retain(|index, _| *index < changed);
        self.line_hashes.retain(|index, _| *index < changed);
        self.replay_to(snapshot, path, code_theme, changed);
    }

    /// First changed line at or after the caller-verified lower bound `from`.
    fn first_changed_line(&self, snapshot: &DocumentSnapshot, from: usize) -> Option<usize> {
        let mut examined = 0u64;
        let mut changed = None;
        for index in from..self.scanned_to {
            examined += 1;
            let Some(cached) = self.line_hashes.get(&index) else {
                // Missing hashes invalidate the remainder of the scanned prefix.
                changed = Some(index);
                break;
            };
            if self.line_hash(snapshot, index) != Some(*cached) {
                changed = Some(index);
                break;
            }
        }
        render_cost::count_highlight_prefix_lines(examined);
        changed
    }

    /// The hash of a line's bytes.
    ///
    /// Hashed from the rope's borrowed chunks, so a line is never
    /// materialized as a `String` to be measured. The hasher is fed the
    /// line's byte stream in pieces; SipHash (which `DefaultHasher` is) is a
    /// streaming hash, so the value depends on the bytes and not on where the
    /// rope happens to keep its chunk boundaries — a line whose text is
    /// unchanged hashes the same in two documents built from the same text.
    fn line_hash(&self, snapshot: &DocumentSnapshot, index: usize) -> Option<u64> {
        let range = snapshot.line_range(index).ok()?;
        let mut hasher = DefaultHasher::new();
        for chunk in snapshot.byte_chunks(range.start, range.end).ok()? {
            hasher.write(chunk);
        }
        Some(hasher.finish())
    }

    /// Replay the machine up to `line` without keeping the spans.
    ///
    /// The spans of the lines before `line` are already cached and are not
    /// rewritten: the machine is being rebuilt, not the colours.
    fn replay_to(
        &mut self,
        snapshot: &DocumentSnapshot,
        path: &str,
        code_theme: &str,
        line: usize,
    ) {
        let Some(syntax) = syntax_for(path) else {
            self.state = None;
            self.cache.clear();
            return;
        };
        let Some(assets) = assets() else {
            self.state = None;
            self.cache.clear();
            return;
        };
        let Some(theme) = assets.theme_set.themes.get(code_theme) else {
            self.state = None;
            self.cache.clear();
            return;
        };
        self.state = Some(HighlightLines::new(syntax, theme));
        self.scanned_to = 0;
        self.scanned_revision = snapshot.revision().get();
        for index in 0..line {
            if !self.advance(snapshot, index) {
                break;
            }
        }
    }

    /// Advance the machine over `index` without keeping its spans.
    fn advance(&mut self, snapshot: &DocumentSnapshot, index: usize) -> bool {
        let Some(state) = self.state.as_mut() else {
            return false;
        };
        let Some(range) = snapshot.line_range(index).ok() else {
            return false;
        };
        let Ok(raw) = snapshot.read_bytes(range.start, range.end) else {
            return false;
        };
        let Some(assets) = assets() else {
            return false;
        };
        if state.highlight_line(&raw, &assets.syntax_set).is_err() {
            return false;
        }
        self.scanned_to = index + 1;
        true
    }

    /// Reset the machine and replay lines `0..=line` from the top.
    ///
    /// The machine's state is valid up to `scanned_to`, so a line past it
    /// continues the scan instead of starting it over: the previous version
    /// cleared the cache and replayed from the top for **every** line past
    /// the viewport, which made a frame cost the square of the viewport's
    /// height.
    fn rescan_to(
        &mut self,
        snapshot: &DocumentSnapshot,
        path: &str,
        code_theme: &str,
        line: usize,
    ) {
        let Some(syntax) = syntax_for(path) else {
            // An extension with no bundled grammar is not an error — it just
            // means this file has no built-in colouring. Leave the machine
            // unset so the cheap path stays cheap.
            self.state = None;
            self.cache.clear();
            return;
        };
        let Some(assets) = assets() else {
            self.state = None;
            self.cache.clear();
            return;
        };
        let Some(theme) = assets.theme_set.themes.get(code_theme) else {
            self.state = None;
            self.cache.clear();
            return;
        };
        if self.state.is_some() && line >= self.scanned_to {
            // The machine already consumed the lines before `scanned_to`, so
            // the scan continues from there and the cached lines stay.
            for index in self.scanned_to..=line {
                if !self.consume(snapshot, index) {
                    break;
                }
            }
            self.evict();
            return;
        }
        self.cache.clear();
        self.state = Some(HighlightLines::new(syntax, theme));
        self.scanned_to = 0;
        self.scanned_revision = snapshot.revision().get();
        for index in 0..=line {
            if !self.consume(snapshot, index) {
                break;
            }
        }
        self.evict();
    }

    /// Highlight one line into the cache, advancing the machine.
    ///
    /// Returns `false` when the line could not be read or parsed, which
    /// ends the scan: every later line's state would be built on a guess.
    fn consume(&mut self, snapshot: &DocumentSnapshot, index: usize) -> bool {
        let Some(state) = self.state.as_mut() else {
            return false;
        };
        let Some(range) = snapshot.line_range(index).ok() else {
            return false;
        };
        let Ok(raw) = snapshot.read_bytes(range.start, range.end) else {
            return false;
        };
        let Some(assets) = assets() else {
            return false;
        };
        let Ok(runs) = state.highlight_line(&raw, &assets.syntax_set) else {
            return false;
        };
        let mut spans = Vec::with_capacity(runs.len());
        // `highlight_line` hands back borrowed slices of the input, so a
        // running offset is enough to recover each run's byte range within the
        // line without a second pass to measure it.
        let mut offset = 0usize;
        for (style, piece) in runs {
            let width = piece.len();
            if width == 0 {
                continue;
            }
            // The plain-text grammar (and some single-line grammars) carry no
            // foreground; leaving those runs out keeps the renderer's base
            // style — which owns the current-line tint — instead of pinning
            // an arbitrary terminal default.
            if style.foreground.a != 0 {
                spans.push(HighlightSpan {
                    range: offset..offset + width,
                    color: Color::Rgb(style.foreground.r, style.foreground.g, style.foreground.b),
                });
            }
            offset += width;
        }
        render_cost::count_highlight_scan();
        self.cache.insert(index, spans);
        // The bytes this line was coloured from, so a later edit can say
        // whether this line changed.
        self.line_hashes.insert(index, hash_bytes(raw.as_bytes()));
        self.scanned_to = index + 1;
        true
    }

    /// Drop the oldest cached lines once the map outgrows its bound.
    ///
    /// Only lines below `scanned_to` are evicted, and never a line the
    /// machine still has state for, so eviction can never silently
    /// invalidate the scan order.
    fn evict(&mut self) {
        while self.cache.len() > MAX_HIGHLIGHT_CACHED_LINES {
            let Some(&oldest) = self.cache.keys().next() else {
                return;
            };
            if oldest >= self.scanned_to {
                return;
            }
            self.cache.remove(&oldest);
        }
    }
}

/// The hash of a line's bytes.
///
/// The hash says **whether** the line changed, not what it changed to. A
/// collision would colour a line from a stale context, which is why the
/// hash is a keyed one rather than a checksum.
fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    hasher.write(bytes);
    hasher.finish()
}

/// Resolve the bundled grammar for a workspace-relative path.
///
/// Returns `None` when no bundled grammar claims the extension, which is
/// the honest answer for a `.md` or an unknown suffix: render it plain and
/// let the LSP layer speak if a server is around.
fn syntax_for(path: &str) -> Option<&'static SyntaxReference> {
    let extension = std::path::Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .filter(|extension| !extension.is_empty())?;
    // `find_syntax_by_extension` is the whole of the match: it is already
    // keyed by the suffix, and `find_syntax_by_token` expects a language id
    // (`rs`, `py`), which a path does not carry.
    let assets = assets()?;
    assets
        .syntax_set
        .find_syntax_by_extension(extension)
        .or_else(|| assets.syntax_set.find_syntax_by_name(extension))
}

/// The comment tokens a buffer's grammar declares.
///
/// Read from the grammar's own `TM_COMMENT_START`/`TM_COMMENT_END` shell
/// variables, through [`syntax_for`]: one selector, so the highlighter and the
/// comment toggle cannot disagree. The strings are the grammar's, trailing
/// spaces included — `"// "`, not `"//"` — which is what makes the toggle its
/// own inverse instead of a normalisation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommentTokens {
    /// `TM_COMMENT_START` with no matching end — what prefixes a line.
    pub line: Option<String>,
    /// The first start/end pair — what wraps a range.
    pub block: Option<(String, String)>,
}

/// One comment token set, already chosen for a gesture.
///
/// Borrowed from a [`CommentTokens`]: the geometry inserts and removes these
/// strings and nothing retains them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommentStyle<'a> {
    /// Prefix every covered line with this token, after its indentation.
    Line(&'a str),
    /// Wrap the covered range with this pair.
    Block {
        /// Placed before the range's first non-whitespace byte.
        start: &'a str,
        /// Placed after the range's last non-whitespace byte.
        end: &'a str,
    },
}

impl CommentTokens {
    /// The style one toggle uses: the pair for `space C`, and for `space c` the
    /// line token with the pair as its fallback.
    ///
    /// `None` when the grammar has no token of the requested kind — a refusal
    /// at the call site, never a guess.
    pub fn style(&self, block: bool) -> Option<CommentStyle<'_>> {
        if block {
            return self
                .block
                .as_ref()
                .map(|(start, end)| CommentStyle::Block { start, end });
        }
        match &self.line {
            Some(line) => Some(CommentStyle::Line(line)),
            None => self
                .block
                .as_ref()
                .map(|(start, end)| CommentStyle::Block { start, end }),
        }
    }
}

/// The comment tokens for `path`'s grammar, or `None` when it declares none.
///
/// `None` is one answer for three cases — no grammar for the extension, a
/// grammar that declares no token (plain text), an empty metadata set — because
/// the outcome is the same: the toggle refuses and names the extension.
pub fn comment_tokens_for(path: &str) -> Option<CommentTokens> {
    let syntax = syntax_for(path)?;
    let assets = assets()?;
    let metadata = assets
        .syntax_set
        .metadata()
        .metadata_for_scope(&[syntax.scope]);
    let tokens = CommentTokens {
        line: metadata.line_comment().map(str::to_string),
        block: metadata
            .block_comment()
            .map(|(start, end)| (start.to_string(), end.to_string())),
    };
    if tokens.line.is_none() && tokens.block.is_none() {
        return None;
    }
    Some(tokens)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_cost;
    use codegg_document::{DocumentBuffer, DocumentLimits, TextEdit, TextTransaction};

    const PATH: &str = "src/main.rs";
    const THEME: &str = "base16-ocean.dark";

    /// Forty lines of ordinary Rust, so a scan is cheap and every line is
    /// distinguishable by its own content.
    fn source_lines() -> String {
        (0..40)
            .map(|index| format!("let value_{index} = {index};\n"))
            .collect()
    }

    /// The byte offset where `line` starts in `text`.
    fn offset_of(text: &str, line: usize) -> usize {
        text.split_inclusive('\n')
            .take(line)
            .map(str::len)
            .sum::<usize>()
    }

    /// Apply one zero-line-count edit that changes `line`'s first word.
    ///
    /// `let` becomes `var`, which is not a Rust keyword: the row's colours
    /// genuinely change, so a cache that served the old spans would be
    /// visibly wrong rather than merely stale.
    fn edit_first_word(buffer: &mut DocumentBuffer, text: &str, line: usize) -> DocumentSnapshot {
        let start = offset_of(text, line);
        buffer
            .apply(
                &TextTransaction::new(vec![TextEdit::new(start..start + 3, "var")]),
                DocumentLimits::default(),
            )
            .expect("the fixture's edit applies")
            .snapshot
    }

    /// Every line's spans from one highlighter, requested in document order.
    fn all_spans(
        highlight: &mut EditorHighlight,
        snapshot: &DocumentSnapshot,
        lines: usize,
    ) -> Vec<Vec<HighlightSpan>> {
        (0..lines)
            .map(|line| {
                highlight
                    .spans_for_line(snapshot, PATH, THEME, line)
                    .to_vec()
            })
            .collect()
    }

    /// Every line's spans from a highlighter that has seen nothing.
    fn fresh_spans(snapshot: &DocumentSnapshot, lines: usize) -> Vec<Vec<HighlightSpan>> {
        all_spans(&mut EditorHighlight::default(), snapshot, lines)
    }

    /// The lines the prefix check re-read, for one piece of work.
    fn prefix_lines(work: impl FnOnce()) -> u64 {
        let before = render_cost::snapshot();
        work();
        render_cost::snapshot()
            .since(&before)
            .highlight_prefix_lines
    }

    fn spans_for(text: &str, path: &str, line: usize) -> Vec<HighlightSpan> {
        let snapshot = DocumentBuffer::new(text).snapshot();
        let mut highlight = EditorHighlight::default();
        highlight
            .spans_for_line(&snapshot, path, "base16-ocean.dark", line)
            .to_vec()
    }

    /// ADR-0034 Option B keeps syntect, but the default sets must not be
    /// loaded by anything a frame calls: that is the whole point of moving
    /// the load to `ensure_highlight_assets`.
    #[test]
    fn the_default_sets_are_loaded_only_by_the_loader() {
        let source = include_str!("editor_highlight.rs");
        // Split so this assertion's own text is not one of the matches it
        // counts.
        let calls = [
            concat!("SyntaxSet::load_defaults", "_newlines()"),
            concat!("ThemeSet::load_defaults", "()"),
        ];
        let mut loaders = Vec::new();
        for call in calls {
            // Exactly one loader per set, and it is not on the draw path.
            assert_eq!(
                source.matches(call).count(),
                1,
                "{call} must be reached from exactly the one loader"
            );
            for (index, _) in source.match_indices(call) {
                let before = &source[..index];
                let fn_at = before
                    .rfind("fn ")
                    .expect("the call sits inside a function");
                let name: String = before[fn_at + 3..]
                    .chars()
                    .take_while(|character| character.is_alphanumeric() || *character == '_')
                    .collect();
                loaders.push(name);
            }
        }
        for name in &loaders {
            assert!(
                name.starts_with("ensure_highlight_assets"),
                "the default sets must only load in the loader, found in {name}"
            );
        }
    }

    #[test]
    fn rust_keywords_and_strings_get_distinct_colors() {
        // `let` is a keyword and `"text"` a string; a scanner that returned
        // one flat run for the line would mean the grammar never matched.
        let spans = spans_for("let value = \"text\";\n", "src/main.rs", 0);
        assert!(
            spans.len() >= 2,
            "expected several coloured runs, got {spans:?}"
        );
        assert!(
            spans.windows(2).any(|pair| pair[0].color != pair[1].color),
            "expected at least two distinct colors, got {spans:?}"
        );
    }

    #[test]
    fn the_body_of_a_block_comment_still_reads_as_a_comment() {
        // This is the whole reason the scan is forward-only rather than
        // per-line: `not a keyword` on line 1 is code-coloured if line 0's
        // `/*` is forgotten.
        let text = "/* a block\nlet value = 1;\n*/\nlet after = 2;\n";
        let after_open = spans_for(text, "src/main.rs", 1);
        let after_close = spans_for(text, "src/main.rs", 3);
        assert!(
            !after_open.is_empty(),
            "the comment body must still be coloured"
        );
        assert_ne!(
            after_open[0].color, after_close[0].color,
            "comment body and code after it must not share a color"
        );
    }

    #[test]
    fn an_unknown_extension_is_plain_rather_than_wrong() {
        let spans = spans_for("some words here\n", "notes.unknownext", 0);
        assert!(spans.is_empty(), "unknown suffix must render plain");
    }

    #[test]
    fn a_different_path_is_a_different_grammar_and_resets_the_scanner() {
        let snapshot = DocumentBuffer::new("let a = 1;\n").snapshot();
        let mut highlight = EditorHighlight::default();
        let first = highlight
            .spans_for_line(&snapshot, "src/main.rs", "base16-ocean.dark", 0)
            .to_vec();
        assert!(!first.is_empty());

        // An extension with no bundled grammar cannot resolve a syntax, so a
        // path switch must clear the previous grammar's spans rather than
        // handing Rust colors to a file that has no Rust in it. (A *different
        // real* grammar would legitimately produce spans, so the honest
        // probe for "did the cache reset" is an unresolvable suffix.)
        let other = highlight
            .spans_for_line(&snapshot, "notes.notagrammar", "base16-ocean.dark", 0)
            .to_vec();
        assert!(other.is_empty(), "switching path must reset the scanner");

        // And the original grammar still works afterwards.
        let again = highlight
            .spans_for_line(&snapshot, "src/main.rs", "base16-ocean.dark", 0)
            .to_vec();
        assert_eq!(again, first, "the Rust spans must be reproducible");
    }

    #[test]
    fn two_fresh_attachments_to_different_text_share_a_key() {
        // Both replicas start at revision 0, so a key of
        // (path, theme, revision) alone cannot tell them apart. This is not
        // hypothetical: reopening a path after discarding edits produces a
        // brand-new replica at revision 0 with different bytes.
        let first = DocumentBuffer::new("let a = 1;\n").snapshot();
        let second = DocumentBuffer::new("let ab = 22;\n").snapshot();
        assert_eq!(first.revision(), second.revision());
        let mut highlight = EditorHighlight::default();
        let before = highlight
            .spans_for_line(&first, "src/main.rs", "base16-ocean.dark", 0)
            .to_vec();
        let _stale = highlight.spans_for_line(&second, "src/main.rs", "base16-ocean.dark", 0);
        assert_eq!(
            before,
            highlight.spans_for_line(&first, "src/main.rs", "base16-ocean.dark", 0),
            "a same-keyed request is served from cache by design"
        );

        highlight.reset();
        assert!(
            highlight.state.is_none() && highlight.cache.is_empty(),
            "reset must drop the parser state and every cached line"
        );
    }

    // ── The prefix check's seed ───────────────────────────────────────

    /// An edit **above** the cached scan is detected.
    ///
    /// This is the direction that must never be optimised away: if the seed
    /// let the check skip lines above the edit, the rows above would keep the
    /// previous content's colours, and the cache is the only source of a
    /// row's spans — a wrong colour here is a correctness defect, not a stale
    /// pixel.
    #[test]
    fn an_edit_above_the_cached_scan_is_still_detected() {
        let text = source_lines();
        let mut buffer = DocumentBuffer::new(&text);
        let mut highlight = EditorHighlight::default();
        // The cache has scanned through line 20.
        let _ = highlight.spans_for_line(&buffer.snapshot(), PATH, THEME, 20);

        let edited = edit_first_word(&mut buffer, &text, 3);
        highlight.note_edit_from(3);
        let cached = all_spans(&mut highlight, &edited, 21);

        assert_eq!(
            cached,
            fresh_spans(&edited, 21),
            "the rows after an edit above the scan must equal a fresh scan"
        );
        assert_ne!(
            cached[3], cached[4],
            "the edited row's colours must have changed, or this test proves nothing"
        );
    }

    /// An edit **below** the cached scan is detected and costs no prefix
    /// read at all.
    #[test]
    fn an_edit_below_the_cached_scan_reads_no_prefix() {
        let text = source_lines();
        let mut buffer = DocumentBuffer::new(&text);
        let mut highlight = EditorHighlight::default();
        let _ = highlight.spans_for_line(&buffer.snapshot(), PATH, THEME, 20);
        let before = all_spans(&mut highlight, &buffer.snapshot(), 21);

        let edited = edit_first_word(&mut buffer, &text, 30);
        highlight.note_edit_from(30);
        let cost = prefix_lines(|| {
            let _ = highlight.spans_for_line(&edited, PATH, THEME, 20);
        });

        assert_eq!(
            cost, 0,
            "an edit below the scan leaves the scanned prefix unchanged: {cost} lines checked"
        );
        assert_eq!(
            all_spans(&mut highlight, &edited, 21),
            before,
            "no scanned row changed, so no scanned row is recoloured"
        );
    }

    /// An edit **near the end** starts the check at the edit.
    ///
    /// The check's job is to find the first row whose content differs. From
    /// line 0 that answer costs every scanned line; from the edit it costs
    /// one.
    #[test]
    fn an_edit_near_the_end_starts_the_check_at_the_edit() {
        let text = source_lines();
        let mut buffer = DocumentBuffer::new(&text);
        let mut highlight = EditorHighlight::default();
        let _ = highlight.spans_for_line(&buffer.snapshot(), PATH, THEME, 39);

        let edited = edit_first_word(&mut buffer, &text, 38);
        highlight.note_edit_from(38);
        let cost = prefix_lines(|| {
            let _ = highlight.spans_for_line(&edited, PATH, THEME, 39);
        });

        assert_eq!(
            cost, 1,
            "the check starts at the edit and stops at the first difference: {cost} lines"
        );
        assert_eq!(
            highlight.spans_for_line(&edited, PATH, THEME, 38).to_vec(),
            fresh_spans(&edited, 39)[38],
            "the edited row is coloured from the context it would have had"
        );
    }

    /// An edit the presentation cannot place still scans from the top.
    ///
    /// The count is the distance from line 0 to the change — four lines for
    /// an edit on line 3 — where a seeded check would have examined one. That
    /// is the price of a change nothing placed, and it is the price that must
    /// be paid: assuming "nothing above the scan changed" without an edit to
    /// place is how a row keeps the previous content's colours.
    #[test]
    fn an_unplaced_edit_still_scans_from_the_top() {
        let text = source_lines();
        let mut buffer = DocumentBuffer::new(&text);
        let mut highlight = EditorHighlight::default();
        let _ = highlight.spans_for_line(&buffer.snapshot(), PATH, THEME, 20);

        let edited = edit_first_word(&mut buffer, &text, 3);
        let cost = prefix_lines(|| {
            let _ = highlight.spans_for_line(&edited, PATH, THEME, 20);
        });

        assert_eq!(
            cost, 4,
            "a change nothing placed is found by walking from line 0: {cost} lines"
        );
        assert_eq!(
            all_spans(&mut highlight, &edited, 21),
            fresh_spans(&edited, 21),
            "an unplaced edit is still detected"
        );
    }

    /// Two edits between frames start the check at the **first** of them.
    #[test]
    fn the_seed_keeps_the_earliest_edit() {
        let text = source_lines();
        let mut buffer = DocumentBuffer::new(&text);
        let mut highlight = EditorHighlight::default();
        let _ = highlight.spans_for_line(&buffer.snapshot(), PATH, THEME, 20);

        let once = edit_first_word(&mut buffer, &text, 7);
        highlight.note_edit_from(7);
        let edited = edit_first_word(&mut buffer, &once.to_string(), 12);
        highlight.note_edit_from(12);

        assert_eq!(
            highlight.pending_edit_from(),
            Some(7),
            "the earliest unverified edit is the one the check must start from"
        );
        assert_eq!(
            all_spans(&mut highlight, &edited, 21),
            fresh_spans(&edited, 21),
            "both edits are detected"
        );
    }

    /// A hit does not rebuild the scan key.
    ///
    /// The key is compared before it is built, so asking for a row of the
    /// document already keyed costs no allocation and — the observable half —
    /// does not reset the cache.
    #[test]
    fn a_hit_does_not_reset_the_cache() {
        let snapshot = DocumentBuffer::new(source_lines()).snapshot();
        let mut highlight = EditorHighlight::default();
        let first = highlight.spans_for_line(&snapshot, PATH, THEME, 4).to_vec();
        assert!(!first.is_empty(), "the fixture row must be coloured");
        let scanned = highlight.scanned_to;

        let again = highlight.spans_for_line(&snapshot, PATH, THEME, 4).to_vec();

        assert_eq!(again, first, "the same row is served from the cache");
        assert_eq!(
            highlight.scanned_to, scanned,
            "a hit must not throw the scan away and rebuild it"
        );
        // A different path *is* a different grammar, so it does reset.
        highlight.spans_for_line(&snapshot, "notes.notagrammar", THEME, 4);
        assert_eq!(
            highlight.scanned_to, 0,
            "a different key must reset the scan"
        );
    }

    /// The keyed hash depends on the bytes, not on where the rope keeps its
    /// leaves.
    ///
    /// `consume` hashes the line it already holds as one slice and
    /// `line_hash` feeds the same hasher the rope's chunks, so the two values
    /// are compared against each other on every frame. If the hasher were
    /// sensitive to how the bytes were split, an unchanged line would look
    /// changed whenever the rope's structure did.
    #[test]
    fn the_keyed_hash_is_a_stream_and_not_a_slice() {
        let mut whole = DefaultHasher::new();
        whole.write(b"let value = 1;\n");
        let mut split = DefaultHasher::new();
        for piece in [b"let ".as_slice(), b"value", b" = 1;", b"\n".as_slice()] {
            split.write(piece);
        }
        assert_eq!(
            whole.finish(),
            split.finish(),
            "the keyed hash must depend on the line's bytes, not on the chunking"
        );
    }

    #[test]
    fn a_document_past_the_scan_bound_disables_highlighting_visibly() {
        let lines = (0..MAX_HIGHLIGHT_SCAN_LINES + 10)
            .map(|index| format!("let value_{index} = {index};\n"))
            .collect::<String>();
        let snapshot = DocumentBuffer::new(&lines).snapshot();
        let mut highlight = EditorHighlight::default();
        assert!(!highlight.is_disabled());
        highlight.spans_for_line(
            &snapshot,
            "src/main.rs",
            "base16-ocean.dark",
            MAX_HIGHLIGHT_SCAN_LINES + 5,
        );
        assert!(
            highlight.is_disabled(),
            "a file past the bound must switch highlighting off, not stall"
        );
        // And it stays off, cheaply, for every later request.
        assert!(highlight
            .spans_for_line(
                &snapshot,
                "src/main.rs",
                "base16-ocean.dark",
                MAX_HIGHLIGHT_SCAN_LINES + 6,
            )
            .is_empty());
    }

    #[test]
    fn rust_declares_a_line_token_and_a_block_pair() {
        let tokens = comment_tokens_for("src/main.rs").expect("Rust declares both");
        assert_eq!(tokens.line.as_deref(), Some("// "));
        assert_eq!(
            tokens.block,
            Some(("/*".to_string(), "*/".to_string())),
            "the pair is the grammar's own, not a guess"
        );
    }

    #[test]
    fn python_declares_its_own_line_token_and_no_block_pair() {
        // The token comes from the grammar, not from a table keyed by the
        // extension: `#` is Python's and `//` is Rust's.
        let tokens = comment_tokens_for("tools/run.py").expect("Python declares a line token");
        assert_eq!(tokens.line.as_deref(), Some("# "));
        assert_eq!(tokens.block, None);
        assert_eq!(
            tokens.style(true),
            None,
            "a grammar with no pair cannot honour `space C`"
        );
    }

    #[test]
    fn a_grammar_with_no_comment_token_answers_none() {
        // Plain Text has a grammar — it highlights — and declares no comment
        // token at all, so the refusal is about the syntax rather than about
        // the file being unknown.
        assert_eq!(comment_tokens_for("notes.txt"), None);
        assert_eq!(comment_tokens_for("src/scratch.zzz"), None, "no grammar");
        assert_eq!(comment_tokens_for(""), None, "no extension");
    }

    #[test]
    fn the_line_style_is_preferred_and_the_block_style_is_forced() {
        let rust = comment_tokens_for("src/main.rs").expect("Rust declares both");
        assert_eq!(rust.style(false), Some(CommentStyle::Line("// ")));
        assert_eq!(
            rust.style(true),
            Some(CommentStyle::Block {
                start: "/*",
                end: "*/"
            })
        );
    }
}
