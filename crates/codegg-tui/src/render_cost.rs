//! Per-thread render-path operation counters.
//!
//! Counts operations, not time, so cache behavior is reproducible without host timing noise.

use std::cell::Cell;

thread_local! {
    /// Composer buffers wrapped.
    static COMPOSER_WRAPS: Cell<u64> = const { Cell::new(0) };
    /// Markdown documents parsed.
    static MARKDOWN_PARSES: Cell<u64> = const { Cell::new(0) };
    /// Syntax-highlight scans.
    static HIGHLIGHT_SCANS: Cell<u64> = const { Cell::new(0) };
    /// Task rows copied for the tasks overlay.
    static TASK_ROW_BUILDS: Cell<u64> = const { Cell::new(0) };
    /// Full task lists derived for the tasks overlay.
    static TASK_LIST_BUILDS: Cell<u64> = const { Cell::new(0) };
    /// Whole-frame buffers retained for a later drag.
    static FRAME_BUFFER_CLONES: Cell<u64> = const { Cell::new(0) };
    /// Sidebar projection populations.
    static SIDEBAR_POPULATIONS: Cell<u64> = const { Cell::new(0) };
    /// Sidebar content line models built.
    static SIDEBAR_LINE_BUILDS: Cell<u64> = const { Cell::new(0) };
    /// Subagent tabs cloned.
    static SUBAGENT_TAB_CLONES: Cell<u64> = const { Cell::new(0) };
    /// Status-bar summaries built.
    static STATUS_SUMMARY_BUILDS: Cell<u64> = const { Cell::new(0) };
    /// Transcript watermark scans.
    static WATERMARK_SCANS: Cell<u64> = const { Cell::new(0) };
    /// File-tree row vocabularies rebuilt.
    static FILE_TREE_ROW_BUILDS: Cell<u64> = const { Cell::new(0) };
    /// File-tree row lists filtered.
    static FILE_TREE_FILTER_PASSES: Cell<u64> = const { Cell::new(0) };
    /// Chat row models rebuilt.
    static CHAT_ROW_BUILDS: Cell<u64> = const { Cell::new(0) };
    /// Chat message bodies wrapped.
    static CHAT_WRAP_PASSES: Cell<u64> = const { Cell::new(0) };
    /// Chat unread counts derived by scanning the window.
    static CHAT_UNREAD_SCANS: Cell<u64> = const { Cell::new(0) };
    /// Parsed hunks copied by the change review.
    static REVIEW_HUNK_COPIES: Cell<u64> = const { Cell::new(0) };
    /// Re-assemblies of the streaming tail's rows.
    static TAIL_ROW_COPIES: Cell<u64> = const { Cell::new(0) };
    /// Message-part rows copied into the transcript.
    static PART_ROW_COPIES: Cell<u64> = const { Cell::new(0) };
    /// Payload parses that build a tool call's displayed body.
    static TOOL_BODY_BUILDS: Cell<u64> = const { Cell::new(0) };
    /// Spans emitted by the code-block wrapper.
    static CODE_BLOCK_SPANS: Cell<u64> = const { Cell::new(0) };
    /// Content reads of a visible editor row.
    static EDITOR_ROW_READS: Cell<u64> = const { Cell::new(0) };
    /// Content bytes those reads examined.
    static EDITOR_ROW_BYTES: Cell<u64> = const { Cell::new(0) };
    /// Steps the editor's semantic-token scan took.
    static EDITOR_TOKEN_SCAN_STEPS: Cell<u64> = const { Cell::new(0) };
    /// Lines the highlight cache's prefix check re-read.
    static HIGHLIGHT_PREFIX_LINES: Cell<u64> = const { Cell::new(0) };
    /// Spans the styled wrap's lookup examined.
    static WRAP_SPAN_RESCANS: Cell<u64> = const { Cell::new(0) };
    /// Display-width passes the styled wrap's item builder made.
    static WRAP_WIDTH_MEASURES: Cell<u64> = const { Cell::new(0) };
}

/// The number of expensive operations the render path has performed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RenderCost {
    /// Composer buffers wrapped.
    pub composer_wraps: u64,
    /// Markdown documents parsed.
    pub markdown_parses: u64,
    /// Syntax-highlight scans.
    pub highlight_scans: u64,
    /// Task rows copied for the tasks overlay.
    pub task_row_builds: u64,
    /// Full task lists derived for the tasks overlay.
    pub task_list_builds: u64,
    /// Whole-frame buffers retained for a later drag.
    pub frame_buffer_clones: u64,
    /// Sidebar projection populations.
    pub sidebar_populations: u64,
    /// Sidebar content line models built.
    pub sidebar_line_builds: u64,
    /// Subagent tabs cloned.
    pub subagent_tab_clones: u64,
    /// Status-bar summaries built.
    pub status_summary_builds: u64,
    /// Transcript watermark scans.
    pub watermark_scans: u64,
    /// File-tree row vocabularies rebuilt: one per flatten into a surface's row list.
    pub file_tree_row_builds: u64,
    /// File-tree row lists filtered: one per pass over a row list with a surface's filter.
    pub file_tree_filter_passes: u64,
    /// Chat row models rebuilt: one per miss of a chat surface's row cache.
    pub chat_row_builds: u64,
    /// Chat message bodies wrapped: one per non-redacted body a row-model build wraps.
    pub chat_wrap_passes: u64,
    /// Chat unread counts derived by scanning the message window; memoized on the window and read marker.
    pub chat_unread_scans: u64,
    /// Parsed hunks copied by the change review; the review borrows its state's patch.
    pub review_hunk_copies: u64,
    /// Re-assemblies of the streaming tail's rows; an unchanged tail reuses prior rows.
    pub tail_row_copies: u64,
    /// Message-part rows copied into the transcript, one per part a rebuild appends.
    pub part_row_copies: u64,
    /// Tool-call **bodies** built for the transcript; a collapsed call builds none.
    /// A collapsed *structured* payload performs one count-only structural read,
    /// which builds no rows and is outside this counter.
    pub tool_body_builds: u64,
    /// Spans emitted by the code-block wrapper: one per **style run** per row.
    pub code_block_spans: u64,
    /// Content reads of a visible editor row, one per row drawn.
    /// The horizontal clamp is memoized, so an unchanged frame reads each row once.
    pub editor_row_reads: u64,
    /// Content bytes those reads examined: the visible horizontal window's bytes.
    /// `MAX_RENDER_LINE_BYTES` caps one row and `MAX_FRAME_SOURCE_BYTES` caps the frame.
    pub editor_row_bytes: u64,
    /// Steps the editor's semantic-token scan took: search probes plus visited tokens
    /// (`O(log tokens + tokens on the row)`).
    pub editor_token_scan_steps: u64,
    /// Lines the highlight cache's prefix check re-read and re-hashed.
    /// The check starts at the first line an edit could have touched; an edit the
    /// presentation cannot place scans from the top.
    pub highlight_prefix_lines: u64,
    /// Spans the styled wrap's span lookup examined while resolving a word's parts or
    /// a separator's style; the cursor advances in source order (`O(spans + words)`).
    pub wrap_span_rescans: u64,
    /// Display-width passes the styled item builder made over a word's pieces;
    /// widths accumulate from the builder's character walk.
    pub wrap_width_measures: u64,
}

impl RenderCost {
    /// The difference between two snapshots; underflow saturates to zero.
    pub fn since(&self, earlier: &RenderCost) -> RenderCost {
        RenderCost {
            composer_wraps: self.composer_wraps.saturating_sub(earlier.composer_wraps),
            markdown_parses: self.markdown_parses.saturating_sub(earlier.markdown_parses),
            highlight_scans: self.highlight_scans.saturating_sub(earlier.highlight_scans),
            task_row_builds: self.task_row_builds.saturating_sub(earlier.task_row_builds),
            task_list_builds: self
                .task_list_builds
                .saturating_sub(earlier.task_list_builds),
            frame_buffer_clones: self
                .frame_buffer_clones
                .saturating_sub(earlier.frame_buffer_clones),
            sidebar_populations: self
                .sidebar_populations
                .saturating_sub(earlier.sidebar_populations),
            sidebar_line_builds: self
                .sidebar_line_builds
                .saturating_sub(earlier.sidebar_line_builds),
            subagent_tab_clones: self
                .subagent_tab_clones
                .saturating_sub(earlier.subagent_tab_clones),
            status_summary_builds: self
                .status_summary_builds
                .saturating_sub(earlier.status_summary_builds),
            watermark_scans: self.watermark_scans.saturating_sub(earlier.watermark_scans),
            file_tree_row_builds: self
                .file_tree_row_builds
                .saturating_sub(earlier.file_tree_row_builds),
            file_tree_filter_passes: self
                .file_tree_filter_passes
                .saturating_sub(earlier.file_tree_filter_passes),
            chat_row_builds: self.chat_row_builds.saturating_sub(earlier.chat_row_builds),
            chat_wrap_passes: self
                .chat_wrap_passes
                .saturating_sub(earlier.chat_wrap_passes),
            chat_unread_scans: self
                .chat_unread_scans
                .saturating_sub(earlier.chat_unread_scans),
            review_hunk_copies: self
                .review_hunk_copies
                .saturating_sub(earlier.review_hunk_copies),
            tail_row_copies: self.tail_row_copies.saturating_sub(earlier.tail_row_copies),
            part_row_copies: self.part_row_copies.saturating_sub(earlier.part_row_copies),
            tool_body_builds: self
                .tool_body_builds
                .saturating_sub(earlier.tool_body_builds),
            code_block_spans: self
                .code_block_spans
                .saturating_sub(earlier.code_block_spans),
            editor_row_reads: self
                .editor_row_reads
                .saturating_sub(earlier.editor_row_reads),
            editor_row_bytes: self
                .editor_row_bytes
                .saturating_sub(earlier.editor_row_bytes),
            editor_token_scan_steps: self
                .editor_token_scan_steps
                .saturating_sub(earlier.editor_token_scan_steps),
            highlight_prefix_lines: self
                .highlight_prefix_lines
                .saturating_sub(earlier.highlight_prefix_lines),
            wrap_span_rescans: self
                .wrap_span_rescans
                .saturating_sub(earlier.wrap_span_rescans),
            wrap_width_measures: self
                .wrap_width_measures
                .saturating_sub(earlier.wrap_width_measures),
        }
    }
}

/// The counts as they are right now, on this thread.
pub fn snapshot() -> RenderCost {
    RenderCost {
        composer_wraps: COMPOSER_WRAPS.get(),
        markdown_parses: MARKDOWN_PARSES.get(),
        highlight_scans: HIGHLIGHT_SCANS.get(),
        task_row_builds: TASK_ROW_BUILDS.get(),
        task_list_builds: TASK_LIST_BUILDS.get(),
        frame_buffer_clones: FRAME_BUFFER_CLONES.get(),
        sidebar_populations: SIDEBAR_POPULATIONS.get(),
        sidebar_line_builds: SIDEBAR_LINE_BUILDS.get(),
        subagent_tab_clones: SUBAGENT_TAB_CLONES.get(),
        status_summary_builds: STATUS_SUMMARY_BUILDS.get(),
        watermark_scans: WATERMARK_SCANS.get(),
        file_tree_row_builds: FILE_TREE_ROW_BUILDS.get(),
        file_tree_filter_passes: FILE_TREE_FILTER_PASSES.get(),
        chat_row_builds: CHAT_ROW_BUILDS.get(),
        chat_wrap_passes: CHAT_WRAP_PASSES.get(),
        chat_unread_scans: CHAT_UNREAD_SCANS.get(),
        review_hunk_copies: REVIEW_HUNK_COPIES.get(),
        tail_row_copies: TAIL_ROW_COPIES.get(),
        part_row_copies: PART_ROW_COPIES.get(),
        tool_body_builds: TOOL_BODY_BUILDS.get(),
        code_block_spans: CODE_BLOCK_SPANS.get(),
        editor_row_reads: EDITOR_ROW_READS.get(),
        editor_row_bytes: EDITOR_ROW_BYTES.get(),
        editor_token_scan_steps: EDITOR_TOKEN_SCAN_STEPS.get(),
        highlight_prefix_lines: HIGHLIGHT_PREFIX_LINES.get(),
        wrap_span_rescans: WRAP_SPAN_RESCANS.get(),
        wrap_width_measures: WRAP_WIDTH_MEASURES.get(),
    }
}

/// Count one composer wrap.
pub(crate) fn count_composer_wrap() {
    COMPOSER_WRAPS.with(|count| count.set(count.get() + 1));
}

/// Count one Markdown parse.
pub(crate) fn count_markdown_parse() {
    MARKDOWN_PARSES.with(|count| count.set(count.get() + 1));
}

/// Count one syntax-highlight scan.
pub(crate) fn count_highlight_scan() {
    HIGHLIGHT_SCANS.with(|count| count.set(count.get() + 1));
}

/// Count the task rows copied for the tasks overlay.
pub(crate) fn count_task_row_build(rows: u64) {
    TASK_ROW_BUILDS.with(|count| count.set(count.get() + rows));
}

/// Count one full task-list derivation for the tasks overlay.
pub(crate) fn count_task_list_build() {
    TASK_LIST_BUILDS.with(|count| count.set(count.get() + 1));
}

/// Count one whole-frame buffer retained for a later drag.
pub(crate) fn count_frame_buffer_clone() {
    FRAME_BUFFER_CLONES.with(|count| count.set(count.get() + 1));
}

/// Count one sidebar projection population.
pub(crate) fn count_sidebar_population() {
    SIDEBAR_POPULATIONS.with(|count| count.set(count.get() + 1));
}

/// Count one sidebar content line model build.
pub(crate) fn count_sidebar_line_build() {
    SIDEBAR_LINE_BUILDS.with(|count| count.set(count.get() + 1));
}

/// Count one subagent tab clone.
pub(crate) fn count_subagent_tab_clone() {
    SUBAGENT_TAB_CLONES.with(|count| count.set(count.get() + 1));
}

/// Count one status-bar summary build.
pub(crate) fn count_status_summary_build() {
    STATUS_SUMMARY_BUILDS.with(|count| count.set(count.get() + 1));
}

/// Count one transcript watermark scan.
pub(crate) fn count_watermark_scan() {
    WATERMARK_SCANS.with(|count| count.set(count.get() + 1));
}

/// Count one flatten of the file tree into a drawable row list.
pub(crate) fn count_file_tree_row_build() {
    FILE_TREE_ROW_BUILDS.with(|count| count.set(count.get() + 1));
}

/// Count one filter pass over a file-tree row list, narrowing or copying it whole.
pub(crate) fn count_file_tree_filter_pass() {
    FILE_TREE_FILTER_PASSES.with(|count| count.set(count.get() + 1));
}

/// Count one full rebuild of a chat surface's row model.
pub(crate) fn count_chat_row_build() {
    CHAT_ROW_BUILDS.with(|count| count.set(count.get() + 1));
}

/// Count one non-redacted chat body wrapped during a row-model build.
pub(crate) fn count_chat_wrap_pass() {
    CHAT_WRAP_PASSES.with(|count| count.set(count.get() + 1));
}

/// Count one unread-count scan of the message window; memo hits count nothing.
pub(crate) fn count_chat_unread_scan() {
    CHAT_UNREAD_SCANS.with(|count| count.set(count.get() + 1));
}

/// Count one parsed hunk copied by the change review.
pub(crate) fn count_review_hunk_copy() {
    REVIEW_HUNK_COPIES.with(|count| count.set(count.get() + 1));
}

/// Count one assembly of the streaming tail's rows.
pub(crate) fn count_tail_row_copy() {
    TAIL_ROW_COPIES.with(|count| count.set(count.get() + 1));
}

/// Count one copy of a message part's rows into the transcript.
pub(crate) fn count_part_row_copy() {
    PART_ROW_COPIES.with(|count| count.set(count.get() + 1));
}

/// Count one tool-call body built for the transcript; a collapsed call builds none.
/// The header's line count is a count-only structural read outside this counter.
pub(crate) fn count_tool_body_build() {
    TOOL_BODY_BUILDS.with(|count| count.set(count.get() + 1));
}

/// Count the spans a code-block wrapper call emitted (one per style run per row).
pub(crate) fn count_code_block_spans(spans: u64) {
    CODE_BLOCK_SPANS.with(|count| count.set(count.get() + spans));
}

/// Count one content read of a visible editor row and the bytes it examined.
pub(crate) fn count_editor_row_read(bytes: usize) {
    let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
    EDITOR_ROW_READS.with(|count| count.set(count.get() + 1));
    EDITOR_ROW_BYTES.with(|count| count.set(count.get().saturating_add(bytes)));
}

/// Count the steps one row's semantic-token scan took: search probes plus visited tokens.
pub(crate) fn count_editor_token_scan_steps(steps: u64) {
    EDITOR_TOKEN_SCAN_STEPS.with(|count| count.set(count.get() + steps));
}

/// Count the lines the highlight cache's prefix check re-read and re-hashed.
pub(crate) fn count_highlight_prefix_lines(lines: u64) {
    HIGHLIGHT_PREFIX_LINES.with(|count| count.set(count.get() + lines));
}

/// Count one span the styled wrap's lookup examined.
pub(crate) fn count_wrap_span_rescan() {
    WRAP_SPAN_RESCANS.with(|count| count.set(count.get() + 1));
}

/// Count one display-width pass the styled wrap's item builder made.
pub(crate) fn count_wrap_width_measure() {
    WRAP_WIDTH_MEASURES.with(|count| count.set(count.get() + 1));
}
