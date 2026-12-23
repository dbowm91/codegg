//! Document editor widget; bounded rendering contract in `docs/tui.md`.
//! Never reads files: bytes arrive through `DocumentController::try_snapshot()`.

use std::sync::Arc;

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use ratatui::Frame;

use codegg_document::DocumentSnapshot;

use crate::document_session::MAX_JUMPLIST_ENTRIES;
use crate::editor::{self, EditorMode, EditorPrefix, EditorViewport};
use crate::editor_inline_assist::{InlineAssistRegion, InlineAssistState, InlinePromptField};
use crate::editor_palette::PaletteRow;
use crate::theme::Theme;

/// Rows of chrome reserved at the bottom of the editor block.
pub(crate) const CHROME_ROWS: u16 = 1;

/// Chrome-cluster drop priority (higher survives longer): safety caveats and notice/armed prefix outrank disclosure, scope/writability, server state, modified, busy.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum ClusterWeight {
    Busy,
    Modified,
    Profile,
    Server,
    Writable,
    Scope,
    Disclosure,
    Caveat,
    Notice,
    Prefix,
}

struct ClusterGroup<'a> {
    weight: ClusterWeight,
    spans: Vec<Span<'a>>,
}

impl<'a> ClusterGroup<'a> {
    fn one(weight: ClusterWeight, text: String, style: Style) -> Self {
        Self {
            weight,
            spans: vec![Span::styled(text, style)],
        }
    }

    fn width(&self) -> usize {
        self.spans.iter().map(|span| span.width()).sum()
    }
}

/// Fit the chrome cluster into `budget` columns, dropping lowest-ranked groups first.
/// Ranking, not position, decides what goes so safety caveats survive narrow rows.
fn fit_cluster(mut groups: Vec<ClusterGroup<'_>>, budget: usize) -> Vec<Span<'_>> {
    let width = |groups: &[ClusterGroup<'_>]| groups.iter().map(ClusterGroup::width).sum::<usize>();
    while groups.len() > 1 && width(&groups) > budget {
        // Lowest rank goes first; among equals the leftmost, so the right end survives.
        let victim = groups
            .iter()
            .enumerate()
            .min_by_key(|(_, group)| group.weight)
            .map(|(index, _)| index)
            .expect("the loop keeps at least one group");
        groups.remove(victim);
    }
    if groups.len() == 1 && groups[0].width() > budget {
        let weight = groups[0].weight;
        let cut = cut_group(&groups[0], budget);
        groups.clear();
        groups.push(ClusterGroup { weight, spans: cut });
    }
    groups.into_iter().flat_map(|group| group.spans).collect()
}

/// Cut a group to `budget` columns, keeping its head.
fn cut_group<'a>(group: &ClusterGroup<'a>, budget: usize) -> Vec<Span<'a>> {
    let mut out: Vec<Span<'_>> = Vec::new();
    let mut used = 0usize;
    for span in &group.spans {
        let width = span.width();
        if used + width <= budget {
            out.push(span.clone());
            used += width;
            continue;
        }
        let remaining = budget.saturating_sub(used);
        if remaining > 0 {
            let text = crate::wrap::ellipsize_to_width(&span.content, remaining);
            out.push(Span::styled(text, span.style));
        }
        break;
    }
    out
}

/// Document editor view; `snapshot` is borrowed per render, never stored.
pub struct EditorWidget<'a> {
    pub path: &'a str,
    pub profile: &'a str,
    /// Inclusive 1-based changed-line ranges; only the gutter cell is recoloured.
    pub changed_lines: &'a [codegg_protocol::git::GitLineRangeDto],
    /// 1-based lines holding daemon-reported breakpoints.
    pub breakpoints: &'a [u32],
    /// 1-based stopped execution line.
    pub execution_line: Option<u32>,
    pub status: &'a str,
    /// Whether `status` is a safety caveat; caveats outrank informational groups.
    pub status_caveat: bool,
    pub notice: Option<&'a str>,
    /// Pre-rendered last find-char failure label, or `""`.
    pub find_note: &'a str,
    /// Pre-rendered pending count label, or `""`; rendered before the armed prefix.
    pub count_label: &'a str,
    pub mode: EditorMode,
    /// Whether the document owns the keyboard (INS focus); the editor route has no composer.
    pub buffer_focused: bool,
    pub pending_prefix: EditorPrefix,
    pub command_active: bool,
    /// Authority root the document is confined to; drives the global/project status badge.
    pub scope: codegg_protocol::document::DocumentScope,
    pub command_line: &'a str,
    pub command_selection: usize,
    pub search_active: bool,
    pub search_line: &'a str,
    pub search_count: usize,
    pub search_partial: bool,
    pub cursor_byte: usize,
    pub writable: bool,
    pub busy: bool,
    /// The controller replica; borrowed, never retained.
    pub snapshot: &'a DocumentSnapshot,
    pub lsp: &'a crate::editor_lsp::EditorLspState,
    pub completion: &'a crate::editor_completion::EditorCompletionState,
    /// Server-free syntax highlight state; LSP semantic tokens stay authoritative on overlap.
    pub highlight: &'a mut crate::editor_highlight::EditorHighlight,
    pub presentation: &'a mut crate::document_session::TuiDocumentPresentation,
    pub theme: Arc<Theme>,
}

/// `space j` picker window rows, bounded like the LSP result panel.
const PICKER_MAX_ROWS: usize = 12;

const PICKER_LINE_DIGITS: usize = 5;

/// Bytes read per picker row; longer lines render from a prefix.
const PICKER_ROW_BYTES: usize = 512;

const PICKER_ROW_CHARS: usize = 60;

struct InlinePromptLayout<'a> {
    instruction_lines: Vec<&'a str>,
    height: u16,
}

impl<'a> InlinePromptLayout<'a> {
    fn new(field: &'a InlinePromptField) -> Self {
        let mut instruction_lines = field.lines();
        if instruction_lines.is_empty() {
            instruction_lines.push("");
        }
        let instruction_rows = instruction_lines.len().clamp(1, 8);
        Self {
            instruction_lines,
            height: (instruction_rows + 3) as u16,
        }
    }
}

/// Move this frame's viewport so the inline prompt band fits below the cursor.
fn fit_inline_prompt_below_cursor(
    viewport: &mut EditorViewport,
    cursor_line: usize,
    band_height: u16,
) -> bool {
    let Some(cursor_row) = cursor_line.checked_sub(viewport.first_line) else {
        return false;
    };
    let visible_lines = viewport.visible_lines as usize;
    if cursor_row >= visible_lines {
        return false;
    }
    let deficit = cursor_row
        .saturating_add(1)
        .saturating_add(band_height as usize)
        .saturating_sub(visible_lines);
    viewport.first_line = viewport.first_line.saturating_add(deficit);
    cursor_line
        .checked_sub(viewport.first_line)
        .is_some_and(|row| {
            row.saturating_add(1).saturating_add(band_height as usize) <= visible_lines
        })
}

impl EditorWidget<'_> {
    pub fn render(self, frame: &mut Frame, area: Rect) {
        self.render_with_inline_assist(frame, area, None, false);
    }

    pub fn render_with_inline_assist(
        mut self,
        frame: &mut Frame,
        area: Rect,
        inline_assist: Option<&InlineAssistState>,
        region_applies: bool,
    ) {
        let theme = Arc::clone(&self.theme);
        let focused = self.buffer_focused;
        // The top border carries no label; every signal lives on the single bottom row.
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(if focused { theme.primary } else { theme.border }))
            .style(Style::default().bg(theme.background));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        if inner.width == 0 || inner.height == 0 {
            return;
        }

        let text_area = Rect {
            x: inner.x,
            y: inner.y,
            width: inner.width,
            height: inner.height.saturating_sub(CHROME_ROWS),
        };
        let is_generating = inline_assist.is_some_and(InlineAssistState::is_generating);
        self.render_chrome(frame, inner, is_generating);
        let region = inline_assist.and_then(InlineAssistState::region);
        let inline_field = inline_assist.and_then(InlineAssistState::field);
        let viewport = if text_area.height > 0 {
            let viewport = self.render_text(frame, text_area, region, region_applies, inline_field);
            if let Some(viewport) = viewport {
                if let Some(region) = region {
                    let in_region =
                        inline_assist.is_some_and(|state| state.cursor_in_region(self.cursor_byte));
                    let field_open = inline_assist.is_some_and(InlineAssistState::is_field_open);
                    if in_region && !is_generating && !field_open && region_applies {
                        self.render_inline_review_menu(frame, text_area, viewport, region);
                    }
                }
            }
            viewport
        } else {
            None
        };
        self.render_command_matches(frame, text_area);
        if self.presentation.jumplist.picker_open() {
            self.render_jumplist_picker(frame, text_area);
        }
        self.render_lsp_panel(frame, area);
        self.render_completion_popup(frame, area, text_area, viewport);
        self.render_command_palette(frame, text_area);
    }

    /// The `space j` jumplist picker, newest first, with line numbers and line text.
    /// Bounded by `MAX_JUMPLIST_ENTRIES` and discloses the bound in its title.
    fn render_jumplist_picker(&self, frame: &mut Frame, text_area: Rect) {
        let jumplist = &self.presentation.jumplist;
        let theme = Arc::clone(&self.theme);
        let rows_available = text_area
            .height
            .saturating_sub(2)
            .min(PICKER_MAX_ROWS as u16)
            .max(1) as usize;
        let len = jumplist.len();
        let visible = len.min(rows_available);
        let start = jumplist
            .cursor()
            .saturating_sub(visible.saturating_sub(1))
            .min(len.saturating_sub(visible));
        // Rows are (gutter, row index, line text); the row index carries the highlight.
        let mut rows: Vec<(String, usize, String)> = Vec::with_capacity(visible);
        for index in start..start + visible {
            let Some(entry) = jumplist.row(index) else {
                continue;
            };
            let line = crate::editor::cursor_line(self.snapshot, entry.byte) + 1;
            let gutter = format!("{line:>width$}  ", width = PICKER_LINE_DIGITS);
            let text = self.picker_line_text(entry.byte);
            rows.push((gutter, index, text));
        }
        // Disclose the bound in the title, not a footer row that narrow windows clip.
        let title = if jumplist.at_bound() {
            format!(
                " jumplist · {len}/{max} · oldest dropped at the bound ",
                max = MAX_JUMPLIST_ENTRIES
            )
        } else {
            format!(" jumplist · {len}/{max} ", max = MAX_JUMPLIST_ENTRIES)
        };
        let body_width = rows
            .iter()
            .map(|(gutter, _, text)| gutter.chars().count() + text.chars().count())
            .max()
            .unwrap_or(0)
            .max(title.chars().count());
        let width = (body_width + 2).min(text_area.width as usize) as u16;
        let height = (rows.len() + 2).min(text_area.height as usize) as u16;
        if width == 0 || height == 0 {
            return;
        }
        let rect = Rect {
            x: text_area.x + text_area.width - width,
            y: text_area.y + text_area.height - height,
            width,
            height,
        };
        let lines: Vec<Line> = rows
            .iter()
            .map(|(gutter, index, text)| {
                let (gutter_style, text_style) = if *index == jumplist.cursor() {
                    let selected = Style::default()
                        .fg(theme.background)
                        .bg(theme.primary)
                        .add_modifier(Modifier::BOLD);
                    (selected, selected)
                } else {
                    (
                        Style::default().fg(theme.muted),
                        Style::default().fg(theme.foreground),
                    )
                };
                Line::from(vec![
                    Span::styled(gutter.clone(), gutter_style),
                    Span::styled(text.clone(), text_style),
                ])
            })
            .collect();
        let block = Block::default()
            .title(title)
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme.primary))
            .style(Style::default().bg(theme.background));
        let inner = block.inner(rect);
        frame.render_widget(Clear, rect);
        frame.render_widget(block, rect);
        frame.render_widget(
            Paragraph::new(lines).style(Style::default().bg(theme.background).fg(theme.foreground)),
            inner,
        );
    }

    fn picker_line_text(&self, byte: usize) -> String {
        let line = crate::editor::cursor_line(self.snapshot, byte);
        let Some(start) = crate::editor::line_start(self.snapshot, line) else {
            return String::new();
        };
        let end = crate::editor::line_content_end(self.snapshot, line).unwrap_or(start);
        let bounded =
            crate::editor::clamp_offset(self.snapshot, start.saturating_add(PICKER_ROW_BYTES))
                .min(end);
        self.snapshot
            .read_bytes(start, bounded)
            .map(|text| {
                text.chars()
                    .take(PICKER_ROW_CHARS)
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .unwrap_or_default()
    }

    /// The editor's single bottom row: mode badge, modal input or path, and status cluster.
    fn render_chrome(&self, frame: &mut Frame, inner: Rect, is_generating: bool) {
        let theme = Arc::clone(&self.theme);
        let row = Rect {
            x: inner.x,
            y: inner.y + inner.height.saturating_sub(CHROME_ROWS),
            width: inner.width,
            height: CHROME_ROWS.min(inner.height),
        };
        if row.height == 0 || row.width == 0 {
            return;
        }
        let available = row.width as usize;
        let mode = match self.mode {
            EditorMode::Normal => "NOR",
            EditorMode::Insert => "INS",
            EditorMode::Select => "SEL",
        };
        let mode_style = match self.mode {
            EditorMode::Normal => Style::default()
                .fg(theme.foreground)
                .add_modifier(Modifier::BOLD),
            EditorMode::Insert => Style::default()
                .fg(theme.primary)
                .add_modifier(Modifier::BOLD),
            EditorMode::Select => Style::default()
                .fg(theme.warning)
                .add_modifier(Modifier::BOLD),
        };
        let mode_width = unicode_width::UnicodeWidthStr::width(mode);
        let badge_width = mode_width
            .saturating_add(usize::from(available > mode_width))
            .min(available);
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(mode, mode_style),
                Span::raw(if badge_width > mode_width { " " } else { "" }),
            ]))
            .style(Style::default().bg(theme.background).fg(theme.foreground)),
            Rect {
                width: badge_width as u16,
                ..row
            },
        );
        if badge_width == available {
            return;
        }

        let content_x = row.x + badge_width as u16;
        let content_width = available.saturating_sub(badge_width);
        let (left_text, left_style) = self.chrome_input();
        let path_width = unicode_width::UnicodeWidthStr::width(left_text.as_str());
        let path_share = path_width.min((content_width / 3).max(1));
        let cluster_budget = content_width.saturating_sub(path_share).saturating_sub(1);
        let right = fit_cluster(self.chrome_cluster(&theme, is_generating), cluster_budget);
        let right_width = right.iter().map(|span| span.width()).sum::<usize>();
        let left_budget = content_width.saturating_sub(right_width + 1).max(1);
        let left_text = crate::wrap::ellipsize_to_width(&left_text, left_budget);
        // Restate the row background so an earlier terminal default does not show through.
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(left_text, left_style)))
                .style(Style::default().bg(theme.background).fg(theme.foreground)),
            Rect {
                x: content_x,
                width: left_budget.min(content_width) as u16,
                ..row
            },
        );
        if right_width == 0 {
            return;
        }
        let right_x = content_x + (content_width - right_width) as u16;
        frame.render_widget(
            Paragraph::new(Line::from(right))
                .style(Style::default().bg(theme.background).fg(theme.foreground)),
            Rect {
                x: right_x,
                width: right_width.min(content_width) as u16,
                ..row
            },
        );
    }

    /// Text after the mode badge: open modal input, else the file path.
    fn chrome_input(&self) -> (String, Style) {
        let theme = Arc::clone(&self.theme);
        if self.search_active {
            return (
                format!("/{}_", self.search_line),
                Style::default()
                    .fg(theme.warning)
                    .add_modifier(Modifier::BOLD),
            );
        }
        if self.command_active {
            return (
                format!(":{}_", self.command_line),
                Style::default()
                    .fg(theme.primary)
                    .add_modifier(Modifier::BOLD),
            );
        }
        (self.path.to_string(), Style::default().fg(theme.muted))
    }

    /// Right-slot cluster in read order: persistent signals, then notice; modal input suppresses it.
    fn chrome_cluster(&self, theme: &Theme, is_generating: bool) -> Vec<ClusterGroup<'_>> {
        // A modal line owns the row, so the cluster is suppressed.
        if self.search_active || self.command_active {
            return Vec::new();
        }
        let mut groups: Vec<ClusterGroup<'_>> = Vec::new();
        // A notice replaces the persistent signals rather than joining them.
        let notice = self.notice;
        if notice.is_none() {
            if self.busy {
                groups.push(ClusterGroup::one(
                    ClusterWeight::Busy,
                    "working… ".to_string(),
                    Style::default()
                        .fg(theme.warning)
                        .add_modifier(Modifier::BOLD),
                ));
            }
            groups.push(ClusterGroup::one(
                if self.status_caveat {
                    ClusterWeight::Caveat
                } else {
                    ClusterWeight::Modified
                },
                format!("{} ", self.status),
                Style::default().fg(if self.status_caveat {
                    theme.warning
                } else {
                    theme.muted
                }),
            ));
            if !self.profile.is_empty() {
                groups.push(ClusterGroup::one(
                    ClusterWeight::Profile,
                    format!("{} ", self.profile),
                    Style::default().fg(theme.muted),
                ));
            }
            if let Some(word) = crate::editor_lsp::editor_server_status_word(
                self.lsp.lsp_sync,
                self.lsp.diagnostics_status,
                self.lsp.scope.is_none(),
            ) {
                let style = match word {
                    "lsp" => Style::default().fg(theme.success),
                    "lsp degraded" => Style::default().fg(theme.warning),
                    "lsp unavailable" => Style::default().fg(theme.error),
                    _ => Style::default().fg(theme.muted),
                };
                groups.push(ClusterGroup::one(
                    ClusterWeight::Server,
                    format!("{word} "),
                    style,
                ));
            }
            // Always show the document's authority root; the path alone cannot distinguish scope.
            groups.push(ClusterGroup::one(
                ClusterWeight::Scope,
                format!(
                    "[{}] ",
                    crate::commands::agent_editor::scope_label(self.scope)
                ),
                Style::default().fg(if self.scope.is_global_agent() {
                    theme.warning
                } else {
                    theme.muted
                }),
            ));
            groups.push(ClusterGroup::one(
                ClusterWeight::Writable,
                if !self.writable {
                    "read-only — edits refused ".to_string()
                } else if crate::commands::agent_editor::is_agent_config_path(self.path, self.scope)
                {
                    format!("{} ", crate::commands::agent_editor::AGENT_EDITOR_HINT)
                } else {
                    "writable ".to_string()
                },
                Style::default().fg(if self.writable {
                    theme.muted
                } else {
                    theme.warning
                }),
            ));
            // Partial semantic coverage is never shown as complete.
            if let Some(note) = self.lsp.semantic_coverage_note() {
                groups.push(ClusterGroup::one(
                    ClusterWeight::Caveat,
                    format!("· {note} "),
                    Style::default().fg(theme.warning),
                ));
            }
            // Repeat the truncation signal in chrome so it survives scrolling.
            if editor::line_is_truncated(
                self.snapshot,
                editor::cursor_line(self.snapshot, self.cursor_byte),
            ) || editor::display_column_truncated(self.snapshot, self.cursor_byte)
            {
                groups.push(ClusterGroup::one(
                    ClusterWeight::Caveat,
                    "· line too long — showing prefix ".to_string(),
                    Style::default().fg(theme.warning),
                ));
            }
        }
        // One disclosure group: count and partial marker must stay together.
        let mut disclosure: Vec<Span<'_>> = Vec::new();
        if is_generating {
            disclosure.push(Span::styled(
                "· generating ",
                Style::default()
                    .fg(theme.warning)
                    .add_modifier(Modifier::BOLD),
            ));
        }
        if self.search_active || self.search_count > 0 {
            let plural = if self.search_count == 1 { "" } else { "es" };
            if self.search_line.is_empty() {
                disclosure.push(Span::styled(
                    "type to search ".to_string(),
                    Style::default().fg(theme.muted),
                ));
            } else if self.search_count == 0 {
                disclosure.push(Span::styled(
                    "no matches ".to_string(),
                    Style::default().fg(theme.error),
                ));
            } else {
                disclosure.push(Span::styled(
                    format!("{} match{} ", self.search_count, plural),
                    Style::default().fg(theme.warning),
                ));
            }
            if self.search_partial {
                // Never let a truncated match list read as complete.
                disclosure.push(Span::styled(
                    "· partial ".to_string(),
                    Style::default().fg(theme.warning),
                ));
            }
            if !self.search_active && self.search_count > 0 {
                disclosure.push(Span::styled(
                    "· n/N next/prev ".to_string(),
                    Style::default().fg(theme.muted),
                ));
            }
        } else if !self.find_note.is_empty() {
            disclosure.push(Span::styled(
                format!("· {} ", self.find_note),
                Style::default().fg(theme.muted),
            ));
        } else if let Some((position, length)) = self.presentation.history_position() {
            // Disclose the history time cursor whenever it is not at the newest change.
            disclosure.push(Span::styled(
                format!("· history {position}/{length} "),
                Style::default().fg(theme.muted),
            ));
        } else if self.presentation.history_trimmed {
            // Disclose when the oldest undo point is pruned by the bound.
            disclosure.push(Span::styled(
                "· history trimmed at its bound ".to_string(),
                Style::default().fg(theme.muted),
            ));
        } else if self.presentation.history_bound_cleared {
            disclosure.push(Span::styled(
                "· history cleared at its bound ".to_string(),
                Style::default().fg(theme.muted),
            ));
        }
        if !disclosure.is_empty() {
            groups.push(ClusterGroup {
                weight: ClusterWeight::Disclosure,
                spans: disclosure,
            });
        }
        if let Some(notice) = notice {
            groups.push(ClusterGroup::one(
                ClusterWeight::Notice,
                format!("{notice} "),
                Style::default().fg(theme.error),
            ));
        }
        // Count label and armed prefix are one gesture: same style, count first.
        if !self.count_label.is_empty() {
            groups.push(ClusterGroup::one(
                ClusterWeight::Prefix,
                self.count_label.to_string(),
                Style::default()
                    .fg(theme.primary)
                    .add_modifier(Modifier::BOLD),
            ));
        }
        // Armed prefix renders last so it is visible at the instant of the keypress.
        let pending = self.pending_prefix.display();
        if !pending.is_empty() {
            groups.push(ClusterGroup::one(
                ClusterWeight::Prefix,
                format!("{pending} "),
                Style::default()
                    .fg(theme.primary)
                    .add_modifier(Modifier::BOLD),
            ));
        }
        groups
    }

    /// The `:` command's fuzzy match overlay, painted above the command line.
    /// An overlay (not an allocated row) keeps the text area height and viewport stable.
    fn render_command_matches(&self, frame: &mut Frame, text_area: Rect) {
        if !self.command_active || text_area.height == 0 {
            return;
        }
        let theme = Arc::clone(&self.theme);
        let matches = editor::complete_editor_command(self.command_line);
        let mut spans: Vec<Span<'_>> = Vec::new();
        if matches.is_empty() {
            spans.push(Span::styled(
                "no matching command",
                Style::default().fg(theme.error),
            ));
        }
        for (index, candidate) in matches.iter().enumerate() {
            if index > 0 {
                spans.push(Span::raw("  "));
            }
            let selected = index == self.command_selection;
            let command = candidate.command;
            spans.push(Span::styled(
                format!(":{}", command.spec()),
                if selected {
                    Style::default()
                        .fg(theme.background)
                        .bg(theme.primary)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme.foreground)
                },
            ));
            spans.push(Span::styled(
                format!(" {}", command.help()),
                Style::default().fg(theme.muted),
            ));
        }
        let row = Rect {
            x: text_area.x,
            y: text_area.y + text_area.height - 1,
            width: text_area.width,
            height: 1,
        };
        frame.render_widget(Clear, row);
        frame.render_widget(
            Paragraph::new(Line::from(spans))
                .style(Style::default().bg(theme.background).fg(theme.foreground)),
            row,
        );
    }

    fn render_text(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        region: Option<&InlineAssistRegion>,
        region_applies: bool,
        field: Option<&InlinePromptField>,
    ) -> Option<EditorViewport> {
        let theme = Arc::clone(&self.theme);
        let prompt_layout = field.map(InlinePromptLayout::new);
        let mut prompt_band_height = prompt_layout
            .as_ref()
            .filter(|layout| area.height >= layout.height.saturating_add(1))
            .map_or(0, |layout| layout.height);
        // Omit the band rather than float it when a document row and the band cannot both fit.
        let valid_region =
            region.filter(|region| self.inline_region_is_valid(region, region_applies));
        let anchor_line = valid_region.and_then(|region| {
            let anchor = usize::try_from(region.anchor).ok()?;
            Some(editor::cursor_line(self.snapshot, anchor))
        });
        let region_capacity = area
            .height
            .saturating_sub(prompt_band_height)
            .saturating_sub(1) as usize;
        let requested_region_height = valid_region
            .map(|region| region.height().min(region_capacity))
            .unwrap_or(0);
        let viewport_height = area
            .height
            .saturating_sub(prompt_band_height)
            .saturating_sub(requested_region_height as u16);
        let mut viewport = editor::resolve_viewport(
            self.presentation,
            self.snapshot,
            area.width,
            viewport_height,
        );
        let region_is_visible = |viewport: EditorViewport| {
            anchor_line.is_some_and(|line| {
                line >= viewport.first_line
                    && line
                        < viewport
                            .first_line
                            .saturating_add(viewport.visible_lines as usize)
            })
        };
        let mut visible_region_height =
            if requested_region_height > 0 && region_is_visible(viewport) {
                requested_region_height
            } else {
                0
            };
        if requested_region_height > 0 && visible_region_height == 0 {
            viewport = editor::resolve_viewport(
                self.presentation,
                self.snapshot,
                area.width,
                area.height.saturating_sub(prompt_band_height),
            );
        }
        let cursor_line = editor::cursor_line(self.snapshot, self.cursor_byte);
        if prompt_band_height > 0
            && !fit_inline_prompt_below_cursor(&mut viewport, cursor_line, prompt_band_height)
        {
            prompt_band_height = 0;
            viewport = editor::resolve_viewport(
                self.presentation,
                self.snapshot,
                area.width,
                area.height.saturating_sub(visible_region_height as u16),
            );
        }
        if visible_region_height > 0 && !region_is_visible(viewport) {
            visible_region_height = 0;
            viewport = editor::resolve_viewport(
                self.presentation,
                self.snapshot,
                area.width,
                area.height.saturating_sub(prompt_band_height),
            );
            if prompt_band_height > 0
                && !fit_inline_prompt_below_cursor(&mut viewport, cursor_line, prompt_band_height)
            {
                prompt_band_height = 0;
                viewport = editor::resolve_viewport(
                    self.presentation,
                    self.snapshot,
                    area.width,
                    area.height,
                );
            }
        }
        let visible_region_line = if visible_region_height > 0 {
            anchor_line.filter(|_| region_is_visible(viewport))
        } else {
            None
        };
        let region_lines = visible_region_line
            .and(valid_region)
            .map(|region| inline_region_lines(region, viewport, visible_region_height, &theme))
            .unwrap_or_default();
        // Resolve the selection once per frame rather than per row.
        let selection = editor::selection_ranges(self.presentation, self.snapshot);
        let gutter_style = Style::default().fg(theme.muted);
        let current_gutter = Style::default()
            .fg(theme.primary)
            .add_modifier(Modifier::BOLD);
        // Current line is a background tint, not a foreground, so syntax colours stay readable.
        let current_style = Style::default().bg(theme.alternate_bg);

        let total_lines = self.snapshot.len_lines();
        let mut lines: Vec<Line> = Vec::with_capacity(
            viewport.visible_lines as usize + prompt_band_height as usize + visible_region_height,
        );
        let mut prompt_band_top_row = None;
        // Frame content-read budget: rows past it render a marker without reading bytes.
        let mut frame_remaining = editor::MAX_FRAME_SOURCE_BYTES;
        for row in 0..viewport.visible_lines as usize {
            let line_index = viewport.first_line + row;
            if line_index >= total_lines {
                break;
            }
            let row_bytes = editor::line_byte_len(self.snapshot, line_index)
                .unwrap_or(0)
                .min(editor::MAX_RENDER_LINE_BYTES);
            let is_current = line_index == cursor_line;
            let number = format!(
                "{:>width$} ",
                line_index + 1,
                width = viewport.gutter as usize - 1
            );
            let diagnostics_path_matches = self
                .lsp
                .scope
                .as_ref()
                .is_none_or(|scope| scope.path == self.path);
            let marker = if diagnostics_path_matches {
                self.lsp
                    .diagnostics
                    .iter()
                    .filter(|diagnostic| {
                        diagnostic.range.path == self.path
                            && diagnostic.range.start_line as usize == line_index
                    })
                    .map(|diagnostic| diagnostic.severity)
                    .min()
            } else {
                None
            };
            let line_number = line_index + 1;
            let debug_line = u32::try_from(line_number).ok();
            let is_execution = debug_line.is_some_and(|line| self.execution_line == Some(line));
            let has_breakpoint = debug_line.is_some_and(|line| self.breakpoints.contains(&line));
            let (marker, marker_color) = if is_execution {
                ("▶", Some(theme.warning))
            } else if has_breakpoint {
                ("●", Some(theme.error))
            } else {
                (
                    match marker {
                        Some(1) => "!",
                        Some(2) => "▲",
                        Some(_) => "·",
                        None => " ",
                    },
                    None,
                )
            };
            let gutter_base = if is_current {
                current_gutter
            } else {
                gutter_style
            };
            let changed_line = self.changed_lines.iter().any(|range| {
                let start = range.start.max(1) as usize;
                let end = range.end as usize;
                line_number >= start && line_number <= end
            });
            let number_style = if changed_line {
                gutter_base.fg(theme.changed)
            } else {
                gutter_base
            };
            let mut spans = if let Some(color) = marker_color {
                vec![
                    Span::styled(number, number_style),
                    Span::styled(marker, gutter_base.fg(color)),
                ]
            } else if changed_line {
                vec![
                    Span::styled(number, number_style),
                    Span::styled(marker, gutter_base),
                ]
            } else {
                vec![Span::styled(format!("{number}{marker}"), gutter_base)]
            };
            let text_style = if is_current {
                current_style
            } else if is_execution {
                Style::default().bg(theme.selection)
            } else {
                Style::default()
            };
            if row_bytes > frame_remaining {
                spans.push(Span::styled(
                    crate::editor::TRUNCATED_LINE_SUFFIX,
                    Style::default()
                        .fg(theme.warning)
                        .add_modifier(Modifier::BOLD),
                ));
            } else {
                frame_remaining = frame_remaining.saturating_sub(row_bytes);
                spans.extend(self.line_spans(
                    line_index,
                    viewport,
                    text_style,
                    &selection,
                    cursor_line,
                ));
            }
            lines.push(Line::from(spans));
            if prompt_band_height > 0 && line_index == cursor_line {
                prompt_band_top_row = Some(lines.len() as u16);
                lines.extend(
                    std::iter::repeat_with(Line::default).take(prompt_band_height as usize),
                );
            }
            if visible_region_line == Some(line_index) {
                lines.extend(region_lines.iter().cloned());
            }
        }
        // An empty document still has one logical line; test text, not line count.
        if self.snapshot.is_empty() {
            lines.clear();
            prompt_band_top_row = None;
            lines.push(Line::from(Span::styled(
                "(empty document)",
                Style::default().fg(theme.muted),
            )));
            if prompt_band_height > 0 && cursor_line == 0 {
                prompt_band_top_row = Some(lines.len() as u16);
                lines.extend(
                    std::iter::repeat_with(Line::default).take(prompt_band_height as usize),
                );
            }
            if visible_region_line == Some(0) {
                lines.extend(region_lines.iter().cloned());
            }
        }
        frame.render_widget(Clear, area);
        // Restate the themed background after `Clear` resets cells to terminal default.
        frame.render_widget(
            Paragraph::new(lines).style(Style::default().bg(theme.background).fg(theme.foreground)),
            area,
        );
        self.render_scrollbar(frame, area, &viewport);
        if let (Some(field), Some(layout), Some(top_row)) =
            (field, prompt_layout.as_ref(), prompt_band_top_row)
        {
            if prompt_band_height > 0 {
                self.render_inline_prompt_band(
                    frame,
                    area,
                    field,
                    &layout.instruction_lines,
                    prompt_band_height,
                    top_row,
                );
            }
        }
        Some(viewport)
    }

    fn inline_region_is_valid(&self, region: &InlineAssistRegion, region_applies: bool) -> bool {
        region_applies
            && usize::try_from(region.anchor).is_ok_and(|anchor| {
                anchor <= self.snapshot.len_bytes()
                    && editor::clamp_offset(self.snapshot, anchor) == anchor
            })
    }

    fn cursor_screen_position(&self, area: Rect, viewport: EditorViewport) -> Option<(u16, u16)> {
        let line = editor::cursor_line(self.snapshot, self.cursor_byte);
        let row = line.checked_sub(viewport.first_line)?;
        if row >= viewport.visible_lines as usize {
            return None;
        }
        let line_start = editor::line_start(self.snapshot, line)?;
        let line_end = editor::line_content_end(self.snapshot, line).unwrap_or(line_start);
        let Ok(line_text) = self.snapshot.read_bytes(line_start, line_end) else {
            return None;
        };
        let mut offset = self
            .cursor_byte
            .saturating_sub(line_start)
            .min(line_text.len());
        while offset > 0 && !line_text.is_char_boundary(offset) {
            offset -= 1;
        }
        let prefix = line_text.get(..offset)?;
        let raw_column = display_width_str(prefix);
        if raw_column < viewport.column {
            return None;
        }
        let column = raw_column - viewport.column;
        if column >= viewport.text_columns as usize {
            return None;
        }
        Some((
            area.x + viewport.gutter + 1 + column as u16,
            area.y + row as u16,
        ))
    }

    fn render_command_palette(&self, frame: &mut Frame, area: Rect) {
        let Some(palette) = self.presentation.command_palette.as_ref() else {
            return;
        };
        if area.width < 24 || area.height < 6 {
            return;
        }
        let theme = Arc::clone(&self.theme);
        let rows = palette.rows();
        let width = area.width.min(72);
        let height = area.height.min(20);
        let rect = Rect {
            x: area.x + (area.width - width) / 2,
            y: area.y + (area.height - height) / 2,
            width,
            height,
        };
        let block = Block::default()
            .title(" commands ")
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme.primary))
            .style(Style::default().bg(theme.background));
        let inner = block.inner(rect);
        frame.render_widget(Clear, rect);
        frame.render_widget(block, rect);
        if inner.width == 0 || inner.height == 0 {
            return;
        }
        let count = format!("{}/{}", rows.len(), palette.total());
        let pad = (inner.width as usize)
            .saturating_sub(display_width_str(&palette.query))
            .saturating_sub(1)
            .saturating_sub(display_width_str(&count));
        let mut lines: Vec<Line> = Vec::new();
        lines.push(Line::from(vec![
            Span::styled(
                palette.query.as_str(),
                Style::default().fg(theme.foreground),
            ),
            Span::styled("█", Style::default().fg(theme.primary)),
            Span::raw(" ".repeat(pad)),
            Span::styled(count, Style::default().fg(theme.muted)),
        ]));
        lines.push(Line::from(Span::styled(
            "─".repeat(inner.width as usize),
            Style::default().fg(theme.border),
        )));
        let name_width = rows
            .iter()
            .map(|row| match row {
                PaletteRow::Command(command) => command.config_name().len(),
                PaletteRow::Key { keys, .. } => keys.len(),
            })
            .max()
            .unwrap_or(0);
        let binding_width = rows
            .iter()
            .map(|row| match row {
                PaletteRow::Command(command) => command.spec().len(),
                PaletteRow::Key { .. } => 0,
            })
            .max()
            .unwrap_or(0);
        let visible = (inner.height as usize).saturating_sub(2).max(1);
        let start = palette
            .selected
            .saturating_sub(visible / 2)
            .min(rows.len().saturating_sub(visible));
        for (index, row) in rows.iter().enumerate().skip(start).take(visible) {
            let (name, binding, description) = match row {
                PaletteRow::Command(command) => (
                    command.config_name().to_string(),
                    command.spec().to_string(),
                    command.help(),
                ),
                PaletteRow::Key { keys, description } => {
                    (keys.to_string(), String::new(), *description)
                }
            };
            let selected = index == palette.selected;
            let marker = if selected { ">" } else { " " };
            lines.push(Line::from(vec![
                Span::styled(
                    format!(" {marker} "),
                    Style::default()
                        .fg(theme.primary)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("{name:<name_width$}"),
                    Style::default().fg(theme.primary),
                ),
                Span::raw("  "),
                Span::styled(
                    format!("{binding:<binding_width$}"),
                    Style::default().fg(theme.muted),
                ),
                Span::raw("  "),
                Span::styled(
                    description,
                    Style::default().fg(if selected {
                        theme.foreground
                    } else {
                        theme.muted
                    }),
                ),
            ]));
        }
        frame.render_widget(Paragraph::new(lines), inner);
    }

    fn render_inline_review_menu(
        &self,
        frame: &mut Frame,
        area: Rect,
        viewport: EditorViewport,
        region: &InlineAssistRegion,
    ) {
        let theme = Arc::clone(&self.theme);
        let Some(anchor) = usize::try_from(region.anchor).ok() else {
            return;
        };
        let line = editor::cursor_line(self.snapshot, anchor);
        let Some(row) = line.checked_sub(viewport.first_line) else {
            return;
        };
        if row >= viewport.visible_lines as usize {
            return;
        }
        let Some(line_start) = editor::line_start(self.snapshot, line) else {
            return;
        };
        let line_end = editor::line_content_end(self.snapshot, line).unwrap_or(line_start);
        let Ok(line_text) = self.snapshot.read_bytes(line_start, line_end) else {
            return;
        };
        let mut offset = anchor.saturating_sub(line_start).min(line_text.len());
        while offset > 0 && !line_text.is_char_boundary(offset) {
            offset -= 1;
        }
        let Some(prefix) = line_text.get(..offset) else {
            return;
        };
        let raw_column = display_width_str(prefix);
        if raw_column < viewport.column {
            return;
        }
        let column = raw_column - viewport.column;
        let label = " [a] accept  [d] deny  [e] edit ";
        let width = label.chars().count() as u16;
        if width + 2 > area.width {
            return;
        }
        let cursor_x = area.x + viewport.gutter + 1 + column as u16;
        let cursor_y = area.y + row as u16;
        let below_region = cursor_y.saturating_add(region.height() as u16 + 1);
        let Some(rect) = inline_menu_placement(
            area,
            cursor_x,
            below_region,
            cursor_y.saturating_sub(1),
            width,
            1,
        ) else {
            return;
        };
        let x = rect.x;
        let y = rect.y;
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                label,
                Style::default()
                    .fg(theme.background)
                    .bg(theme.primary)
                    .add_modifier(Modifier::BOLD),
            ))),
            Rect {
                x,
                y,
                width,
                height: 1,
            },
        );
    }

    fn render_inline_prompt_band(
        &self,
        frame: &mut Frame,
        area: Rect,
        field: &InlinePromptField,
        instruction_lines: &[&str],
        height: u16,
        top_row: u16,
    ) {
        if area.width == 0 || height == 0 || top_row.saturating_add(height) > area.height {
            return;
        }
        let theme = Arc::clone(&self.theme);
        let rect = Rect {
            x: area.x,
            y: area.y + top_row,
            width: area.width,
            height,
        };
        let block = Block::default()
            .title(format!(" inline [{}] ", field.mode().badge()))
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme.primary))
            .style(Style::default().bg(theme.background));
        let inner = block.inner(rect);
        frame.render_widget(Clear, rect);
        frame.render_widget(block, rect);
        if inner.width == 0 || inner.height == 0 {
            return;
        }
        let choices = Line::from(vec![
            Span::styled(" model ", Style::default().fg(theme.muted)),
            Span::styled(
                field.model_label().to_string(),
                Style::default().fg(theme.primary),
            ),
            Span::styled("  effort ", Style::default().fg(theme.muted)),
            Span::styled(field.effort_label(), Style::default().fg(theme.primary)),
        ]);
        frame.render_widget(
            Paragraph::new(choices)
                .style(Style::default().bg(theme.background).fg(theme.foreground)),
            Rect {
                height: 1.min(inner.height),
                ..inner
            },
        );
        let prompt_area = Rect {
            y: inner.y.saturating_add(1),
            height: inner.height.saturating_sub(1),
            ..inner
        };
        if prompt_area.width == 0 || prompt_area.height == 0 {
            return;
        }
        let caret_line = field.caret_line().min(instruction_lines.len() - 1);
        let caret_source = instruction_lines[caret_line];
        let caret_line_start = instruction_lines
            .iter()
            .take(caret_line)
            .map(|line| line.len().saturating_add(1))
            .sum::<usize>();
        let mut caret_byte = field
            .caret()
            .saturating_sub(caret_line_start)
            .min(caret_source.len());
        while !caret_source.is_char_boundary(caret_byte) {
            caret_byte = caret_byte.saturating_sub(1);
        }
        let caret_column = unicode_width::UnicodeWidthStr::width(&caret_source[..caret_byte]);
        let horizontal_scroll =
            caret_column.saturating_sub(prompt_area.width.saturating_sub(1) as usize);
        let row_count = prompt_area.height as usize;
        let max_scroll = instruction_lines.len().saturating_sub(row_count);
        let mut first_line = field.scroll().min(max_scroll);
        if caret_line < first_line {
            first_line = caret_line;
        } else if caret_line >= first_line.saturating_add(row_count) {
            first_line = caret_line.saturating_add(1).saturating_sub(row_count);
        }
        first_line = first_line.min(max_scroll);
        let body_style = Style::default().fg(theme.foreground);
        let caret_style = Style::default()
            .fg(theme.background)
            .bg(theme.primary)
            .add_modifier(Modifier::BOLD);
        let prompt_lines = instruction_lines
            .iter()
            .enumerate()
            .skip(first_line)
            .take(row_count)
            .map(|(line_index, line)| {
                let visible_start = display_byte_index(line, horizontal_scroll);
                let visible_end = display_byte_index(
                    line,
                    horizontal_scroll.saturating_add(prompt_area.width as usize),
                );
                let visible = line.get(visible_start..visible_end).unwrap_or("");
                let mut spans = Vec::new();
                let is_caret_line = line_index == caret_line
                    && caret_column >= horizontal_scroll
                    && caret_column < horizontal_scroll.saturating_add(prompt_area.width as usize)
                    && caret_byte >= visible_start
                    && caret_byte <= visible_end;
                if is_caret_line {
                    let local_caret = caret_byte.saturating_sub(visible_start).min(visible.len());
                    if local_caret > 0 {
                        spans.push(Span::styled(visible[..local_caret].to_string(), body_style));
                    }
                    if local_caret < visible.len() {
                        let caret_end = visible[local_caret..]
                            .char_indices()
                            .nth(1)
                            .map(|(offset, _)| local_caret + offset)
                            .unwrap_or(visible.len());
                        spans.push(Span::styled(
                            visible[local_caret..caret_end].to_string(),
                            caret_style,
                        ));
                        if caret_end < visible.len() {
                            spans.push(Span::styled(visible[caret_end..].to_string(), body_style));
                        }
                    } else {
                        spans.push(Span::styled(" ", caret_style));
                    }
                } else {
                    spans.push(Span::styled(visible.to_string(), body_style));
                }
                Line::from(spans)
            })
            .collect::<Vec<_>>();
        frame.render_widget(
            Paragraph::new(prompt_lines)
                .style(Style::default().bg(theme.background).fg(theme.foreground)),
            prompt_area,
        );
    }

    /// The scrollbar in the column reserved by the viewport.
    fn render_scrollbar(&self, frame: &mut Frame, area: Rect, viewport: &EditorViewport) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let theme = Arc::clone(&self.theme);
        let total = self.snapshot.len_lines().max(1);
        let visible = (viewport.visible_lines as usize).max(1);
        let track = area.height as usize;
        // The thumb is at least one row so a document that fits still shows a scrollbar.
        let thumb = visible.min(total).clamp(1, track);
        let max_first = total.saturating_sub(visible);
        let first = viewport.first_line.min(max_first);
        // A zero divisor means the whole document fits; thumb goes at the top.
        let offset = first
            .saturating_mul(track - thumb)
            .checked_div(max_first)
            .unwrap_or(0);
        let thumb_style = Style::default().fg(theme.primary);
        let track_style = Style::default().fg(theme.border);
        let lines: Vec<Line> = (0..track)
            .map(|row| {
                let in_thumb = row >= offset && row < offset + thumb;
                Line::from(Span::styled(
                    if in_thumb { "█" } else { "│" },
                    if in_thumb { thumb_style } else { track_style },
                ))
            })
            .collect();
        frame.render_widget(
            Paragraph::new(lines).style(Style::default().bg(theme.background)),
            Rect {
                x: area.x + area.width - 1,
                y: area.y,
                width: 1,
                height: area.height,
            },
        );
    }

    fn lsp_panel_title(full: &'static str, compact: &'static str, width: u16) -> &'static str {
        if full.chars().count() <= width.saturating_sub(2) as usize {
            full
        } else {
            compact
        }
    }

    fn render_lsp_panel(&self, frame: &mut Frame, area: Rect) {
        use crate::editor_lsp::{DiagnosticsViewStatus, EditorLspPanel};
        let Some(panel) = self.lsp.panel else { return };
        let height = area.height.min(12);
        let width = area.width.min(100);
        if height < 3 || width < 12 {
            return;
        }
        let rect = Rect::new(
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
        );
        let theme = Arc::clone(&self.theme);
        // Code-action payload scrolls its own window to the selected action; others use panel scroll.
        let (title, compact, mut lines, scroll) = match panel {
            EditorLspPanel::Diagnostics => {
                let status = match self.lsp.diagnostics_status {
                    DiagnosticsViewStatus::Idle => "not requested".to_string(),
                    DiagnosticsViewStatus::Loading => "refreshing".to_string(),
                    DiagnosticsViewStatus::Ready => "current".to_string(),
                    DiagnosticsViewStatus::NotReady => "language server not ready".to_string(),
                    DiagnosticsViewStatus::Unavailable => "unavailable".to_string(),
                };
                let stale = if self.lsp.diagnostics_stale {
                    " · showing stale results"
                } else {
                    ""
                };
                let mut lines = vec![Line::from(Span::styled(
                    format!("{status}{stale}"),
                    Style::default().fg(theme.warning),
                ))];
                lines.extend(self.lsp.diagnostics.iter().take(8).enumerate().map(
                    |(index, item)| {
                        Line::from(format!(
                            "{}{}:{} [{}] {}",
                            if index == self.lsp.selected_index {
                                "> "
                            } else {
                                "  "
                            },
                            item.range.start_line + 1,
                            item.range.start_column + 1,
                            severity_label(item.severity),
                            crate::editor_lsp::truncate_chars(&item.message, 120)
                        ))
                    },
                ));
                if self.lsp.diagnostics.is_empty()
                    && self.lsp.diagnostics_status == DiagnosticsViewStatus::Ready
                {
                    lines.push(Line::from("No diagnostics"));
                }
                (
                    " Diagnostics · Enter jump · r refresh · Esc close ",
                    " Diagnostics · Enter jump · r · Esc ",
                    lines,
                    self.lsp.selected_index,
                )
            }
            EditorLspPanel::WorkspaceDiagnostics => {
                let status = match self.lsp.diagnostics_status {
                    DiagnosticsViewStatus::Idle => "not requested",
                    DiagnosticsViewStatus::Loading => "refreshing",
                    DiagnosticsViewStatus::Ready => "current",
                    DiagnosticsViewStatus::NotReady => "language server not ready",
                    DiagnosticsViewStatus::Unavailable => "unavailable",
                };
                let stale = if self.lsp.diagnostics_stale {
                    " · showing stale results"
                } else {
                    ""
                };
                let mut lines = vec![Line::from(Span::styled(
                    format!("{status}{stale}"),
                    Style::default().fg(theme.warning),
                ))];
                let count = self.lsp.workspace_diagnostics.len();
                let start = self
                    .lsp
                    .selected_index
                    .saturating_sub(7)
                    .min(count.saturating_sub(8));
                lines.extend(
                    self.lsp
                        .workspace_diagnostics
                        .iter()
                        .skip(start)
                        .take(8)
                        .enumerate()
                        .map(|(offset, item)| {
                            let index = start + offset;
                            Line::from(format!(
                                "{}{}:{}:{} [{}] {}",
                                if index == self.lsp.selected_index {
                                    " >"
                                } else {
                                    "  "
                                },
                                crate::editor_lsp::truncate_chars(&item.path, 56),
                                item.diagnostic.range.start_line + 1,
                                item.diagnostic.range.start_column + 1,
                                severity_label(item.diagnostic.severity),
                                crate::editor_lsp::truncate_chars(&item.diagnostic.message, 72)
                            ))
                        }),
                );
                if count == 0 && self.lsp.diagnostics_status == DiagnosticsViewStatus::Ready {
                    lines.push(Line::from("No workspace diagnostics"));
                }
                if self.lsp.workspace_diagnostics_truncated {
                    lines.push(Line::from("Workspace list capped at 128 diagnostics"));
                }
                (
                    " Workspace diagnostics · j/k scroll · r refresh · Esc close ",
                    " Workspace diagnostics · j/k · r · Esc ",
                    lines,
                    start,
                )
            }
            EditorLspPanel::ReadResult => {
                let mut lines = Vec::new();
                // Title states what Enter does; location opens a file, code action opens change review.
                let mut title = " LSP result · Enter opens safe target · Esc close ";
                let mut compact = " LSP result · Enter · Esc ";
                let mut scroll = self.lsp.selected_index;
                if self.lsp.read_loading {
                    lines.push(Line::from("Request in progress…"));
                }
                if let Some(error) = &self.lsp.read_error {
                    lines.push(Line::from(crate::editor_lsp::truncate_chars(error, 120)));
                }
                if let Some(result) = &self.lsp.read_result {
                    use codegg_protocol::lsp::{LspReadPayloadDto, LspReadStatus};
                    if matches!(result.payload, Some(LspReadPayloadDto::CodeActions { .. })) {
                        title = " LSP code actions · Enter reviews · Esc close ";
                        compact = " LSP code actions · Enter · Esc ";
                    }
                    if result.status == LspReadStatus::NotReady {
                        lines.push(Line::from("Language server not ready"));
                    }
                    if result.status == LspReadStatus::Ambiguous {
                        // Not an empty result: do not show "No results" when the daemon declined to choose a server.
                        lines.push(Line::from(
                            "Several language servers are running for this project",
                        ));
                    }
                    if result.status == LspReadStatus::Unsupported {
                        // A live server lacking the capability must not read as "not ready".
                        let capability = match result.payload.as_ref() {
                            Some(LspReadPayloadDto::UnsupportedCapability { capability }) => {
                                capability.as_str()
                            }
                            _ => "this operation",
                        };
                        lines.push(Line::from(format!(
                            "The language server does not support this ({capability})"
                        )));
                    }
                    match result.payload.as_ref() {
                        Some(LspReadPayloadDto::Hover { text, .. }) => lines.extend(
                            crate::editor_lsp::hover_lines(text)
                                .into_iter()
                                .map(Line::from),
                        ),
                        Some(LspReadPayloadDto::Locations { locations, .. }) => lines.extend(
                            locations.iter().take(8).enumerate().map(|(index, loc)| {
                                Line::from(format!(
                                    "{}{}:{} · {}",
                                    if index == self.lsp.selected_index {
                                        "> "
                                    } else {
                                        "  "
                                    },
                                    loc.path,
                                    loc.start_line + 1,
                                    loc.workspace_relative_path
                                        .as_deref()
                                        .unwrap_or("outside project; display only")
                                ))
                            }),
                        ),
                        Some(LspReadPayloadDto::Symbols { symbols, .. }) => lines.extend(
                            symbols.iter().take(8).enumerate().map(|(index, symbol)| {
                                Line::from(format!(
                                    "{}{} · {}:{}",
                                    if index == self.lsp.selected_index {
                                        "> "
                                    } else {
                                        "  "
                                    },
                                    crate::editor_lsp::truncate_chars(&symbol.name, 80),
                                    symbol.range.path,
                                    symbol.range.start_line + 1
                                ))
                            }),
                        ),
                        Some(LspReadPayloadDto::AmbiguousClients { candidates }) => {
                            lines.push(Line::from("Name one to answer:"));
                            lines.extend(candidates.iter().take(8).map(|candidate| {
                                Line::from(format!(
                                    "  · {}",
                                    crate::editor_lsp::truncate_chars(candidate, 80)
                                ))
                            }));
                        }
                        Some(LspReadPayloadDto::Highlights { highlights, .. }) => {
                            lines.extend(highlights.iter().take(8).enumerate().map(
                                |(index, entry)| {
                                    Line::from(format!(
                                        "{}{}:{} · {}",
                                        if index == self.lsp.selected_index {
                                            "> "
                                        } else {
                                            "  "
                                        },
                                        entry.range.start_line + 1,
                                        entry.range.start_column + 1,
                                        // Carry the server's read/write classification verbatim (same contract as LspSymbolDto::kind).
                                        match entry.kind {
                                            Some(2) => "read",
                                            Some(3) => "write",
                                            Some(_) => "text",
                                            None => "occurrence",
                                        }
                                    ))
                                },
                            ))
                        }
                        Some(LspReadPayloadDto::SelectionRanges { ranges, truncated }) => {
                            lines.extend(ranges.iter().take(8).enumerate().map(
                                |(index, range)| {
                                    Line::from(format!(
                                        "{}{}:{}–{}:{}{}",
                                        if index == self.lsp.selected_index {
                                            "> "
                                        } else {
                                            "  "
                                        },
                                        range.start_line + 1,
                                        range.start_column + 1,
                                        range.end_line + 1,
                                        range.end_column + 1,
                                        if index == 0 { " · innermost" } else { "" },
                                    ))
                                },
                            ));
                            if *truncated {
                                lines.push(Line::from("  … larger structural ranges omitted"));
                            }
                        }
                        Some(LspReadPayloadDto::FormatPreview(preview)) => {
                            if preview.diff.is_empty() {
                                lines.push(Line::from("Already formatted — no changes"));
                            } else {
                                if preview.base_stale {
                                    lines.push(Line::from(
                                        "The file changed while this preview was built; it is stale",
                                    ));
                                }
                                lines.push(Line::from(format!(
                                    "{} edit(s) · {}",
                                    preview.edit_count,
                                    preview_disposition(
                                        preview.truncated,
                                        preview.candidate.is_some()
                                    )
                                )));
                                lines.extend(preview.diff.lines().take(16).map(|line| {
                                    Line::from(crate::editor_lsp::truncate_chars(line, 200))
                                }));
                            }
                        }
                        Some(LspReadPayloadDto::RenamePreview(preview)) => {
                            lines.push(Line::from(format!(
                                "{} → {} · {} edit(s) in {} file(s) · {}",
                                preview.old_name.as_deref().unwrap_or("(symbol)"),
                                preview.new_name,
                                preview.edit_count,
                                preview.files.len(),
                                preview_disposition(preview.truncated, preview.candidate.is_some())
                            )));
                            if preview.base_stale {
                                lines.push(Line::from(
                                    "A file changed while this preview was built; it is stale",
                                ));
                            }
                            lines.extend(preview.files.iter().take(8).enumerate().map(
                                |(index, file)| {
                                    Line::from(format!(
                                        "{}{} · {} edit(s)",
                                        if index == self.lsp.selected_index {
                                            "> "
                                        } else {
                                            "  "
                                        },
                                        file.path,
                                        file.edit_count
                                    ))
                                },
                            ));
                            lines.extend(preview.warnings.iter().take(4).map(|warning| {
                                Line::from(format!(
                                    "  ! {}",
                                    crate::editor_lsp::truncate_chars(warning, 120)
                                ))
                            }));
                        }
                        Some(LspReadPayloadDto::CodeActions { actions, truncated }) => {
                            if actions.is_empty() {
                                lines.push(Line::from("No code actions at this position"));
                            } else {
                                // Window follows the selection so Enter never applies an action the reader cannot see.
                                const VISIBLE_ACTIONS: usize = 8;
                                let selected = self.lsp.selected_index.min(actions.len() - 1);
                                let start = selected.saturating_sub(VISIBLE_ACTIONS - 1);
                                lines.extend(
                                    actions[start..]
                                        .iter()
                                        .take(VISIBLE_ACTIONS)
                                        .enumerate()
                                        .map(|(offset, action)| {
                                            let index = start + offset;
                                            let kind = action.kind.as_deref().unwrap_or("action");
                                            let preferred = if action.preferred {
                                                " · preferred"
                                            } else {
                                                ""
                                            };
                                            // Same disposition words Enter will report if the action is unappliable.
                                            let disposition = match crate::editor_lsp::
                                                code_action_unavailable_reason(action)
                                            {
                                                Some(reason) => reason,
                                                None => "ready to apply".to_string(),
                                            };
                                            Line::from(format!(
                                                "{}{} · {kind}{preferred} · {disposition}",
                                                if index == selected { "> " } else { "  " },
                                                crate::editor_lsp::truncate_chars(
                                                    &action.title,
                                                    80
                                                )
                                            ))
                                        }),
                                );
                                scroll = selected - start;
                                if *truncated {
                                    lines.push(Line::from(
                                        "  … the server offered more actions than the result carries",
                                    ));
                                } else if actions.len() > VISIBLE_ACTIONS {
                                    lines.push(Line::from(format!(
                                        "  … {} actions offered; the panel shows {VISIBLE_ACTIONS} at a time",
                                        actions.len()
                                    )));
                                }
                            }
                        }
                        // Semantic tokens render as an overlay elsewhere; explicit arms keep new payloads from falling through to "No results".
                        Some(LspReadPayloadDto::SemanticTokens { .. }) => {}
                        Some(LspReadPayloadDto::UnsupportedCapability { .. }) => {}
                        // SignatureHelp is model-only; no TUI gesture requests it.
                        Some(LspReadPayloadDto::SignatureHelp { .. }) => {}
                        None => {}
                    }
                }
                if lines.is_empty() {
                    lines.push(Line::from("No results"));
                }
                (title, compact, lines, scroll)
            }
        };
        let title = Self::lsp_panel_title(title, compact, width);
        let block = Block::default()
            .title(title)
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme.primary))
            .style(Style::default().bg(theme.background));
        let inner = block.inner(rect);
        frame.render_widget(Clear, rect);
        frame.render_widget(block, rect);
        lines.truncate(inner.height as usize);
        frame.render_widget(Paragraph::new(lines).scroll((scroll as u16, 0)), inner);
    }

    /// Bounded completion popup: renders typed candidates and explicit non-ready states only,
    /// never reads document text; untrusted candidate strings arrive pre-sanitized.
    fn render_completion_popup(
        &self,
        frame: &mut Frame,
        area: Rect,
        placement_area: Rect,
        viewport: Option<EditorViewport>,
    ) {
        use crate::editor_completion::{
            sanitize_completion_text, CompletionViewStatus, MAX_COMPLETION_DETAIL_CHARS,
            MAX_COMPLETION_LABEL_CHARS, MAX_COMPLETION_POPUP_ROWS, MAX_COMPLETION_POPUP_WIDTH,
        };
        let state = self.completion;
        if !state.is_open()
            || (matches!(state.status, CompletionViewStatus::Ready) && state.candidates.is_empty())
        {
            return;
        }
        let Some(status) = state.status_line() else {
            return;
        };
        let theme = Arc::clone(&self.theme);
        let mut lines: Vec<Line> = Vec::new();
        match state.status {
            CompletionViewStatus::Loading => {
                lines.push(Line::from("Requesting…"));
            }
            CompletionViewStatus::Ready => {
                if !state.candidates.is_empty() {
                    let rows = MAX_COMPLETION_POPUP_ROWS;
                    let start = state
                        .selected
                        .min(state.candidates.len().saturating_sub(1))
                        .saturating_sub(rows / 2)
                        .min(state.candidates.len().saturating_sub(rows));
                    for (offset, candidate) in
                        state.candidates.iter().skip(start).take(rows).enumerate()
                    {
                        let index = start + offset;
                        let applicable = matches!(
                            candidate.applicability,
                            codegg_protocol::lsp::LspCompletionApplicabilityDto::Applicable { .. }
                        );
                        let mut row = format!(
                            "{} {}",
                            if index == state.selected { ">" } else { " " },
                            sanitize_completion_text(&candidate.label, MAX_COMPLETION_LABEL_CHARS),
                        );
                        if let Some(kind) = &candidate.kind {
                            row.push_str("  (");
                            row.push_str(&sanitize_completion_text(kind, 24));
                            row.push(')');
                        }
                        if let Some(detail) = &candidate.detail {
                            let detail =
                                sanitize_completion_text(detail, MAX_COMPLETION_DETAIL_CHARS);
                            if !detail.is_empty() {
                                row.push_str("  ");
                                row.push_str(&detail);
                            }
                        }
                        if !applicable {
                            row.push_str("  · ");
                            row.push_str(completion_unavailable_reason(&candidate.applicability));
                        }
                        let style = if index == state.selected {
                            Style::default().bg(theme.selection).fg(theme.foreground)
                        } else if applicable {
                            Style::default().fg(theme.foreground)
                        } else {
                            Style::default().fg(theme.muted)
                        };
                        lines.push(Line::from(Span::styled(row, style)));
                    }
                }
            }
            CompletionViewStatus::NotReady => {
                lines.push(Line::from("Language server warming — retry shortly"));
            }
            CompletionViewStatus::Stale => {
                lines.push(Line::from("Document changed — press F8 to refresh"));
            }
            CompletionViewStatus::Unsynced => {
                lines.push(Line::from("Server hasn't seen this revision yet"));
            }
            CompletionViewStatus::Unsupported => {
                lines.push(Line::from("Server has no completion provider"));
            }
            CompletionViewStatus::Error => {
                lines.push(Line::from(sanitize_completion_text(
                    state.error.as_deref().unwrap_or("completion failed"),
                    120,
                )));
            }
            CompletionViewStatus::Idle => return,
        }
        if state.truncated {
            lines.push(Line::from(Span::styled(
                "…list truncated",
                Style::default().fg(theme.warning),
            )));
        } else if state.incomplete {
            lines.push(Line::from(Span::styled(
                "…more may exist server-side",
                Style::default().fg(theme.warning),
            )));
        }
        let title = format!(" Completion · {status} ");
        let footer = " ↑↓ select · Enter apply · Esc ";
        let content_width = lines
            .iter()
            .map(|line| line.width())
            .max()
            .unwrap_or(0)
            .max(display_width_str(&title))
            .max(display_width_str(footer));
        let height = ((lines.len() + 2) as u16).min(area.height).min(16);
        let width = content_width
            .saturating_add(2)
            .max(24)
            .min(MAX_COMPLETION_POPUP_WIDTH as usize)
            .min(area.width as usize) as u16;
        if height < 3 || width < 24 {
            return;
        }
        let Some(viewport) = viewport else {
            return;
        };
        let Some((cursor_x, cursor_y)) = self.cursor_screen_position(placement_area, viewport)
        else {
            return;
        };
        let Some(rect) =
            completion_popup_placement(placement_area, cursor_x, cursor_y, width, height)
        else {
            return;
        };
        let block = Block::default()
            .title(title)
            .title_bottom(footer)
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme.primary))
            .style(Style::default().bg(theme.background));
        let inner = block.inner(rect);
        frame.render_widget(Clear, rect);
        frame.render_widget(block, rect);
        lines.truncate(inner.height as usize);
        frame.render_widget(Paragraph::new(lines), inner);
    }

    /// Visible display-column slice of `line_index`, truncated to viewport width.
    fn line_slice(&self, line_index: usize, viewport: EditorViewport) -> String {
        let Some(start) = editor::line_start(self.snapshot, line_index) else {
            return String::new();
        };
        let end = editor::line_content_end(self.snapshot, line_index).unwrap_or(start);
        let window_end = editor::bounded_prefix_end(self.snapshot, start, end);
        let text = match self.snapshot.read_bytes(start, window_end) {
            Ok(text) => text,
            Err(_) => return String::new(),
        };
        let width = viewport.text_columns as usize;
        if viewport.column == 0 && display_width_str(&text) <= width {
            return text;
        }
        let mut out = String::new();
        let mut consumed = 0usize;
        for ch in text.chars() {
            let char_width = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
            if consumed + char_width > viewport.column + width {
                break;
            }
            if consumed >= viewport.column {
                out.push(ch);
            }
            consumed += char_width;
        }
        out
    }

    /// The bytes this row's spans are built from: a column window from the line start.
    /// Bounds stay `MAX_RENDER_LINE_BYTES` and `MAX_FRAME_SOURCE_BYTES`; zero-width
    /// marks may grow the window to the line's end.
    fn row_window(
        &self,
        start: usize,
        end: usize,
        column: usize,
        limit: usize,
    ) -> Option<RowWindow> {
        let head_reach = self.head_reach(start, end);
        // Include one character of headroom for a head cell at the window edge.
        let mut budget = start
            .saturating_add(limit.saturating_add(2).saturating_mul(4))
            .max(start.saturating_add(head_reach.map_or(0, |reach| reach.saturating_add(4))))
            .min(end);
        loop {
            // Round the budget down to a character boundary; a split range would blank the row.
            let read_end = self.boundary_at_or_before(start, budget);
            let text = self.snapshot.read_bytes(start, read_end).ok()?;
            crate::render_cost::count_editor_row_read(text.len());
            let window = visible_window(&text, column, limit);
            if window.settled || read_end >= end {
                return Some(RowWindow {
                    window_bytes: text,
                    start: window.start,
                    end: window.end,
                    started: window.started,
                });
            }
            let grown = start
                .saturating_add(budget.saturating_sub(start).saturating_mul(2))
                .max(start.saturating_add(64));
            budget = end.min(grown);
        }
    }

    /// Largest character boundary at or below `budget`, never below `start`.
    fn boundary_at_or_before(&self, start: usize, budget: usize) -> usize {
        let mut candidate = budget.max(start);
        while candidate > start && !self.snapshot.is_byte_boundary(candidate) {
            candidate -= 1;
        }
        candidate
    }

    /// Furthest byte a cursor or selection head can paint on this row (heads may lie outside the window).
    fn head_reach(&self, line_start: usize, line_end: usize) -> Option<usize> {
        std::iter::once(self.cursor_byte)
            .chain(
                self.presentation
                    .selections
                    .iter()
                    .map(|selection| selection.head.byte),
            )
            .filter(|byte| *byte >= line_start && *byte < line_end)
            .map(|byte| byte - line_start)
            .max()
    }

    /// Build styled spans for one row; layers in order: syntax, search, selection,
    /// diagnostic, cursor. Background layers also pin foreground for readability.
    fn line_spans(
        &mut self,
        line_index: usize,
        viewport: EditorViewport,
        base: Style,
        selection: &[std::ops::Range<usize>],
        cursor_line: usize,
    ) -> Vec<Span<'static>> {
        use crate::editor_lsp::utf16_column_to_byte;
        let Some(start) = editor::line_start(self.snapshot, line_index) else {
            return vec![];
        };
        let end = editor::line_content_end(self.snapshot, line_index).unwrap_or(start);
        // Past 32 KiB, render the prefix as plain text with a visible marker.
        if editor::bounded_prefix_end(self.snapshot, start, end) < end {
            // A truncated row is a 32 KiB marker; highlight the whole row when selected.
            let whole_line_selected = selection
                .iter()
                .any(|range| range.start <= start && range.end > start);
            let base = if whole_line_selected {
                base.patch(Style::default().bg(self.theme.selection))
            } else {
                base
            };
            let mut spans = vec![Span::styled(self.line_slice(line_index, viewport), base)];
            spans.push(Span::styled(
                crate::editor::TRUNCATED_LINE_SUFFIX,
                Style::default()
                    .fg(self.theme.warning)
                    .add_modifier(Modifier::BOLD),
            ));
            return spans;
        }
        // line_len is the full line length, not the window read length.
        let line_len = end.saturating_sub(start);
        let limit = viewport
            .column
            .saturating_add(viewport.text_columns as usize);
        let Some(window) = self.row_window(start, end, viewport.column, limit) else {
            return vec![];
        };
        let line = window.window_bytes;
        // Selection membership is row-level: an empty line's byte range has no cell.
        let row_selected = self.presentation.selections.iter().any(|selection| {
            editor::line_selection_covers_line(self.snapshot, selection, line_index)
        });
        if !window.started && viewport.column > 0 {
            return vec![Span::styled(String::new(), base)];
        }
        // Zero-width-only rows are drawn whole, so their read is the line, not the window.
        let (visible_start, visible_end) = if window.started {
            (window.start, window.end)
        } else {
            (0, line.len())
        };
        let visible_end = visible_end.max(visible_start).min(line.len());
        let diagnostic_ranges = if self
            .lsp
            .scope
            .as_ref()
            .is_none_or(|scope| scope.path == self.path)
        {
            diagnostic_ranges_for_line(
                self.path,
                line_index,
                &line,
                line_len,
                visible_start..visible_end,
                &self.lsp.diagnostics,
            )
        } else {
            Vec::new()
        };
        let mut boundaries = vec![visible_start, visible_end];
        for (range, _) in &diagnostic_ranges {
            boundaries.push(range.start);
            boundaries.push(range.end);
        }
        // Foreground priority: LSP semantic token first, built-in scan second.
        let mut syntax_ranges: Vec<(std::ops::Range<usize>, Style)> = Vec::new();
        // Row tokens form an ascending run; partition finds the start in O(log tokens).
        let mut token_scan_steps = 0u64;
        let mut token_cursor = self.lsp.semantic_tokens.partition_point(|token| {
            token_scan_steps += 1;
            (token.line as usize) < line_index
        });
        // A token past the read prefix clips to the window end, not a malformed token.
        let read_units: usize = match self.lsp.semantic_tokens.get(token_cursor) {
            Some(token) if token.line as usize == line_index => {
                line.chars().map(char::len_utf16).sum()
            }
            _ => 0,
        };
        while let Some(token) = self.lsp.semantic_tokens.get(token_cursor) {
            if token.line as usize != line_index {
                break;
            }
            token_scan_steps += 1;
            token_cursor += 1;
            // Unknown token types render plain without erasing neighboring valid spans.
            let Some(style) = token_style(&self.theme, &token.token_type) else {
                continue;
            };
            let Some(token_end) = token.character.checked_add(token.length) else {
                continue;
            };
            let Some(token_start) = utf16_column_to_byte(&line, token.character) else {
                continue;
            };
            let token_end = match utf16_column_to_byte(&line, token_end) {
                Some(end) => end,
                None if usize::try_from(token_end).is_ok_and(|column| column > read_units) => {
                    line.len()
                }
                None => continue,
            };
            let range = token_start.max(visible_start)..token_end.min(visible_end);
            if range.start < range.end {
                boundaries.push(range.start);
                boundaries.push(range.end);
                syntax_ranges.push((range, style));
            }
        }
        crate::render_cost::count_editor_token_scan_steps(token_scan_steps);
        // Keep LSP and scan runs separate: LSP outranks scan wherever it covers a segment.
        let lsp_ranges = syntax_ranges.len();
        for span in self.highlight.spans_for_line(
            self.snapshot,
            self.path,
            &self.theme.code_theme,
            line_index,
        ) {
            let range = span.range.start.max(visible_start)..span.range.end.min(visible_end);
            if range.start < range.end {
                boundaries.push(range.start);
                boundaries.push(range.end);
                syntax_ranges.push((range, Style::default().fg(span.color)));
            }
        }
        // Match spans ascend and do not overlap; partition finds the row's first match.
        let search_ranges = {
            if self.presentation.search_line.is_empty() {
                Vec::new()
            } else {
                let absolute_start = start;
                let absolute_end = start + line_len;
                let first = self
                    .presentation
                    .search_matches
                    .partition_point(|span| span.start < absolute_start);
                self.presentation
                    .search_matches
                    .iter()
                    .skip(first)
                    .take_while(|span| span.start < absolute_end)
                    .map(|span| {
                        let from = span
                            .start
                            .saturating_sub(start)
                            .clamp(visible_start, visible_end);
                        let to = span
                            .end
                            .saturating_sub(start)
                            .clamp(visible_start, visible_end);
                        from..to
                    })
                    .filter(|range| range.start < range.end)
                    .collect::<Vec<_>>()
            }
        };
        for range in &search_ranges {
            boundaries.push(range.start);
            boundaries.push(range.end);
        }
        // Include heads past the last character; the end-of-line cursor must stay visible.
        let head_cells = self.head_cells(
            start,
            &line,
            line_len,
            line_index,
            visible_start,
            visible_end,
            cursor_line,
        );
        for (from, to, _) in &head_cells {
            boundaries.push(*from);
            boundaries.push(*to);
        }
        let cursor_style = self.cursor_style();
        let extra_head_style = self.extra_head_style();
        boundaries.sort_unstable();
        boundaries.dedup();
        // Each run and segments ascend; one cursor per run avoids quadratic scans.
        let mut lsp_cursor = 0usize;
        let mut scan_cursor = lsp_ranges;
        let mut spans: Vec<Span<'static>> = boundaries
            .windows(2)
            .filter_map(|pair| {
                let range = pair[0]..pair[1];
                if range.start == range.end {
                    return None;
                }
                // Only a virtual head cell past line end misses the slice; render a space.
                let text = match line.get(range.clone()) {
                    Some(text) => text.to_string(),
                    None if head_cells.iter().any(|(from, _, _)| *from == range.start) => {
                        " ".to_string()
                    }
                    None => return None,
                };
                let style =
                    match covering_style(&syntax_ranges, &mut lsp_cursor, lsp_ranges, &range) {
                        Some(token_style) => base.patch(token_style),
                        None => match covering_style(
                            &syntax_ranges,
                            &mut scan_cursor,
                            syntax_ranges.len(),
                            &range,
                        ) {
                            Some(token_style) => base.patch(token_style),
                            None => base,
                        },
                    };
                // Selection membership is over the whole set of selections, clipped per segment.
                let selected = row_selected
                    || selection.iter().any(|member| {
                        let from = member.start.saturating_sub(start);
                        let to = member.end.saturating_sub(start);
                        from < range.end && to > range.start
                    });
                let searched = search_ranges
                    .iter()
                    .any(|found| found.start <= range.start && found.end >= range.end);
                let style = if searched {
                    style.patch(
                        Style::default()
                            .bg(self.theme.selection_dim)
                            .fg(self.theme.foreground),
                    )
                } else {
                    style
                };
                let style = if selected {
                    style.patch(
                        Style::default()
                            .bg(self.theme.selection)
                            .fg(self.theme.foreground),
                    )
                } else {
                    style
                };
                let diagnostic_severity = diagnostic_ranges
                    .iter()
                    .filter(|(diagnostic, _)| {
                        diagnostic.start <= range.start && diagnostic.end >= range.end
                    })
                    .map(|(_, severity)| *severity)
                    .min_by_key(|severity| diagnostic_severity_rank(*severity));
                let style = if let Some(severity) = diagnostic_severity {
                    let color = match severity {
                        1 => self.theme.error,
                        2 => self.theme.warning,
                        _ => self.theme.muted,
                    };
                    style.patch(
                        Style::default()
                            .fg(color)
                            .add_modifier(Modifier::UNDERLINED),
                    )
                } else {
                    style
                };
                // Heads paint last so nothing covers them; they patch rather than replace,
                // and the primary head wins over an extra sharing its cell.
                let at_primary = head_cells
                    .iter()
                    .any(|(from, _, is_primary)| *is_primary && *from == range.start);
                let at_extra = head_cells
                    .iter()
                    .any(|(from, _, is_primary)| !*is_primary && *from == range.start);
                let style = if at_primary {
                    style.patch(cursor_style)
                } else if at_extra {
                    style.patch(extra_head_style)
                } else {
                    style
                };
                Some(Span::styled(text, style))
            })
            .collect();
        if row_selected {
            // A whole-row selection paints to the end of the text area, including empty lines.
            let painted: usize = spans.iter().map(|span| span.width()).sum();
            let filler = (viewport.text_columns as usize).saturating_sub(painted);
            if filler > 0 {
                spans.push(Span::styled(
                    " ".repeat(filler),
                    base.patch(
                        Style::default()
                            .bg(self.theme.selection)
                            .fg(self.theme.foreground),
                    ),
                ));
            }
        }
        spans
    }

    /// A byte offset's cell on this row, or `None` when scrolled out of the horizontal window.
    fn cell_for_offset(
        &self,
        byte: usize,
        line_start: usize,
        line: &str,
        line_len: usize,
        visible_start: usize,
        visible_end: usize,
    ) -> Option<(usize, usize)> {
        let at = byte.saturating_sub(line_start).min(line_len);
        // Only at the end of a fully visible row is there a virtual cell past the text.
        if at == visible_end && visible_end < line_len {
            return None;
        }
        if at < visible_start {
            return None;
        }
        let end = line[at..]
            .chars()
            .next()
            .map_or(at + 1, |ch| at + ch.len_utf8());
        Some((at, end.max(at + 1)))
    }

    /// Every selection head on this row, as line-relative byte ranges with whether it is
    /// the cursor; only the cursor carries cursor styling.
    fn head_cells(
        &self,
        line_start: usize,
        line: &str,
        line_len: usize,
        line_index: usize,
        visible_start: usize,
        visible_end: usize,
        cursor_line: usize,
    ) -> Vec<(usize, usize, bool)> {
        let mut cells: Vec<(usize, usize, bool)> = self
            .presentation
            .selections
            .iter()
            .filter(|selection| {
                editor::cursor_line(self.snapshot, selection.head.byte) == line_index
                    && selection.head.byte != self.cursor_byte
            })
            .filter_map(|selection| {
                self.cell_for_offset(
                    selection.head.byte,
                    line_start,
                    line,
                    line_len,
                    visible_start,
                    visible_end,
                )
                .map(|(from, to)| (from, to, false))
            })
            .collect();
        if let Some((from, to)) = self.cursor_cell(
            line_start,
            line,
            line_len,
            line_index,
            visible_start,
            visible_end,
            cursor_line,
        ) {
            cells.push((from, to, true));
        }
        cells
    }

    /// The cursor's cell on this row, or `None` if on another line or scrolled out.
    fn cursor_cell(
        &self,
        line_start: usize,
        line: &str,
        line_len: usize,
        line_index: usize,
        visible_start: usize,
        visible_end: usize,
        cursor_line: usize,
    ) -> Option<(usize, usize)> {
        if line_index != cursor_line {
            return None;
        }
        self.cell_for_offset(
            self.cursor_byte,
            line_start,
            line,
            line_len,
            visible_start,
            visible_end,
        )
    }

    /// Extra selection heads use the accent background so they read apart from selection and cursor.
    fn extra_head_style(&self) -> Style {
        Style::default()
            .fg(self.theme.background)
            .bg(self.theme.primary)
            .add_modifier(Modifier::BOLD)
    }

    /// Cursor style: reverse video in Normal mode so it stays legible over any syntax colour.
    fn cursor_style(&self) -> Style {
        if self.buffer_focused {
            Style::default()
                .fg(self.theme.primary)
                .add_modifier(Modifier::UNDERLINED)
        } else {
            Style::default()
                .fg(self.theme.background)
                .bg(self.theme.foreground)
        }
    }
}

fn diagnostic_severity_rank(severity: u32) -> u8 {
    match severity {
        1 => 0, // error
        2 => 1, // warning
        _ => 2, // informational and unknown severities
    }
}

/// Project diagnostics covering a row's bounded line prefix into byte ranges.
/// Malformed or out-of-line UTF-16 columns are refused.
fn diagnostic_ranges_for_line(
    path: &str,
    line_index: usize,
    line: &str,
    full_line_len: usize,
    visible: std::ops::Range<usize>,
    diagnostics: &[codegg_protocol::lsp::LspDiagnosticDto],
) -> Vec<(std::ops::Range<usize>, u32)> {
    use crate::editor_lsp::utf16_column_to_byte;

    if visible.start >= visible.end || visible.end > line.len() {
        return Vec::new();
    }
    let read_units = line.chars().map(char::len_utf16).sum::<usize>();
    let byte_at_column = |column: u32| {
        let target = usize::try_from(column).ok()?;
        utf16_column_to_byte(line, column)
            .or_else(|| (line.len() < full_line_len && target > read_units).then_some(line.len()))
    };
    let mut ranges = Vec::new();
    for diagnostic in diagnostics {
        let range = &diagnostic.range;
        let Ok(start_line) = usize::try_from(range.start_line) else {
            continue;
        };
        let Ok(end_line) = usize::try_from(range.end_line) else {
            continue;
        };
        if range.path != path
            || start_line > end_line
            || line_index < start_line
            || line_index > end_line
        {
            continue;
        }
        let start = if line_index == start_line {
            let Some(start) = byte_at_column(range.start_column) else {
                continue;
            };
            start
        } else {
            0
        };
        let end = if line_index == end_line {
            let Some(end) = byte_at_column(range.end_column) else {
                continue;
            };
            end
        } else {
            line.len()
        };
        let clipped = start.max(visible.start)..end.min(visible.end);
        if clipped.start < clipped.end {
            ranges.push((clipped, diagnostic.severity));
        }
    }
    ranges
}

fn severity_label(severity: u32) -> &'static str {
    match severity {
        1 => "error",
        2 => "warning",
        3 => "info",
        _ => "hint",
    }
}

/// Map an LSP semantic-token class to a theme slot; `None` means render plain.
pub(crate) fn token_style(theme: &Theme, token_type: &str) -> Option<Style> {
    Some(match token_type {
        "keyword" | "modifier" => Style::default()
            .fg(theme.primary)
            .add_modifier(Modifier::BOLD),
        "string" | "regexp" => Style::default().fg(theme.success),
        "number" => Style::default().fg(theme.warning),
        "comment" => Style::default()
            .fg(theme.muted)
            .add_modifier(Modifier::ITALIC),
        "function" | "method" | "macro" => Style::default().fg(theme.secondary),
        "type" | "class" | "enum" | "struct" | "interface" | "typeParameter" | "namespace" => {
            Style::default().fg(theme.primary)
        }
        "variable" | "parameter" | "property" | "enumMember" | "event" | "operator"
        | "decorator" | "label" => Style::default().fg(theme.foreground),
        _ => return None,
    })
}

fn inline_menu_placement(
    area: Rect,
    cursor_x: u16,
    preferred_y: u16,
    fallback_y: u16,
    width: u16,
    height: u16,
) -> Option<Rect> {
    if width > area.width || height > area.height {
        return None;
    }
    let right = area.x + area.width;
    let bottom = area.y + area.height;
    let mut x = cursor_x.saturating_add(1);
    if x.saturating_add(width) > right {
        x = cursor_x.saturating_sub(width);
    }
    if x < area.x {
        x = area.x;
    }
    if x.saturating_add(width) > right {
        x = right - width;
    }
    let mut y = preferred_y;
    if y.saturating_add(height) > bottom {
        y = fallback_y;
    }
    if y < area.y {
        y = area.y;
    }
    if y.saturating_add(height) > bottom {
        return None;
    }
    Some(Rect {
        x,
        y,
        width,
        height,
    })
}

fn completion_unavailable_reason(
    applicability: &codegg_protocol::lsp::LspCompletionApplicabilityDto,
) -> &'static str {
    use codegg_protocol::lsp::LspCompletionApplicabilityDto as Applicability;
    use codegg_protocol::lsp::LspCompletionUnsupportedReason as Reason;
    match applicability {
        Applicability::Applicable { .. } => "",
        Applicability::NonApplicable { reason } => match reason {
            Reason::Snippet => "snippet",
            Reason::AdditionalEdits => "needs extra edits",
            Reason::Command => "has a server command",
            Reason::OutOfRange => "out of range",
            Reason::EditTooLarge => "too large",
            Reason::InsertAndReplace => "insert and replace",
        },
    }
}

fn completion_popup_placement(
    area: Rect,
    cursor_x: u16,
    cursor_y: u16,
    width: u16,
    height: u16,
) -> Option<Rect> {
    if width > area.width || height > area.height {
        return None;
    }
    let right = area.x + area.width;
    let bottom = area.y + area.height;
    let mut x = cursor_x;
    if x.saturating_add(width) > right {
        x = cursor_x.saturating_sub(width);
    }
    if x < area.x {
        x = area.x;
    }
    if x.saturating_add(width) > right {
        x = right - width;
    }
    let mut y = cursor_y.saturating_add(1);
    if y.saturating_add(height) > bottom {
        y = cursor_y.saturating_sub(height);
    }
    if y < area.y {
        y = area.y;
    }
    if y.saturating_add(height) > bottom {
        return None;
    }
    Some(Rect {
        x,
        y,
        width,
        height,
    })
}

fn display_width_str(text: &str) -> usize {
    use unicode_width::UnicodeWidthStr;
    UnicodeWidthStr::width(text)
}

/// Where the horizontal window falls within a row's bytes.
#[derive(Debug, Clone, Copy)]
struct VisibleWindow {
    /// First byte of the first character ending past the scroll column.
    start: usize,
    /// Exclusive end of the last character beginning before the window end.
    end: usize,
    /// Whether a first visible character was found.
    started: bool,
    /// Whether the walk stopped at the window end rather than input end.
    settled: bool,
}

/// Visible byte window of `text` at `column` with `limit` columns; wide chars at either edge stay whole.
fn visible_window(text: &str, column: usize, limit: usize) -> VisibleWindow {
    let mut display = 0usize;
    let mut visible_start = text.len();
    let mut visible_end = text.len();
    let mut started = false;
    for (byte, ch) in text.char_indices() {
        let width = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
        let next = display.saturating_add(width);
        if !started && next > column {
            visible_start = byte;
            started = true;
        }
        if started && display < limit {
            visible_end = byte + ch.len_utf8();
        }
        display = next;
        if started && display >= limit {
            return VisibleWindow {
                start: visible_start,
                end: visible_end,
                started,
                settled: true,
            };
        }
    }
    VisibleWindow {
        start: visible_start,
        end: visible_end,
        started,
        settled: false,
    }
}

/// One row's bounded read and its visible window; built and dropped per row.
struct RowWindow {
    /// Line bytes from line start to window end (or further to cover a head cell).
    window_bytes: String,
    /// Visible window start offset from line start.
    start: usize,
    /// Visible window exclusive end offset from line start.
    end: usize,
    /// Whether a visible character was found.
    started: bool,
}

/// Style of the first range in `ranges[*cursor..end]` covering `segment`, advancing `cursor`.
fn covering_style(
    ranges: &[(std::ops::Range<usize>, Style)],
    cursor: &mut usize,
    end: usize,
    segment: &std::ops::Range<usize>,
) -> Option<Style> {
    while *cursor < end {
        if ranges[*cursor].0.end > segment.start {
            break;
        }
        *cursor += 1;
    }
    if *cursor >= end {
        return None;
    }
    let (range, style) = &ranges[*cursor];
    (range.start <= segment.start && range.end >= segment.end).then_some(*style)
}

/// What the panel says will happen to the change; a truncated preview is never applicable.
fn preview_disposition(truncated: bool, has_candidate: bool) -> &'static str {
    if has_candidate {
        "ready to apply"
    } else if truncated {
        "not applied — the preview is truncated"
    } else {
        "not applied"
    }
}

fn inline_region_lines(
    region: &InlineAssistRegion,
    viewport: EditorViewport,
    height: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    if height == 0 {
        return Vec::new();
    }
    let style = Style::default()
        .fg(theme.background)
        .bg(theme.primary)
        .add_modifier(Modifier::BOLD | Modifier::ITALIC);
    let prefix = format!("{:width$}▎", "", width = viewport.gutter as usize);
    let width = viewport.text_columns as usize;
    let mut source_lines = region
        .generated_text
        .lines()
        .take(height)
        .collect::<Vec<_>>();
    if source_lines.is_empty() {
        source_lines.push("");
    }
    source_lines
        .into_iter()
        .map(|source| {
            let visible = display_window(source, viewport.column, width);
            let visible_width = unicode_width::UnicodeWidthStr::width(visible.as_str());
            Line::from(vec![
                Span::styled(prefix.clone(), style),
                Span::styled(visible, style),
                Span::styled(" ".repeat(width.saturating_sub(visible_width)), style),
            ])
        })
        .collect()
}

fn display_window(text: &str, offset: usize, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let mut column = 0usize;
    let mut shown = 0usize;
    let mut visible = String::new();
    for character in text.chars() {
        let character_width = unicode_width::UnicodeWidthChar::width(character).unwrap_or(0);
        let next_column = column.saturating_add(character_width);
        if next_column <= offset {
            column = next_column;
            continue;
        }
        if column < offset {
            let partial_width = next_column.saturating_sub(offset);
            if shown.saturating_add(partial_width) > width {
                break;
            }
            visible.push_str(&" ".repeat(partial_width));
            shown = shown.saturating_add(partial_width);
            column = next_column;
            continue;
        }
        if shown.saturating_add(character_width) > width {
            break;
        }
        visible.push(character);
        shown = shown.saturating_add(character_width);
        column = next_column;
    }
    visible
}

fn display_byte_index(text: &str, column_limit: usize) -> usize {
    let mut column = 0usize;
    for (byte, character) in text.char_indices() {
        let next_column =
            column.saturating_add(unicode_width::UnicodeWidthChar::width(character).unwrap_or(0));
        if next_column > column_limit {
            return byte;
        }
        column = next_column;
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document_session::TuiDocumentPresentation;
    use crate::editor::FindNote;
    use codegg_document::DocumentBuffer;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    struct Options<'a> {
        status: &'a str,
        notice: Option<&'a str>,
        status_caveat: bool,
        find_note: &'a str,
        count_label: &'a str,
        mode: EditorMode,
        buffer_focused: bool,
        pending_prefix: EditorPrefix,
        command_active: bool,
        command_line: &'a str,
        command_selection: usize,
        search_active: bool,
        search_line: &'a str,
        search_count: usize,
        search_partial: bool,
        selections: Vec<crate::helix_selection::Selection<editor::EditorPoint>>,
        search_matches: Vec<std::ops::Range<usize>>,
        /// History position `(applied, retained)` and whether the last prune cleared it.
        history: (usize, usize),
        history_cleared: bool,
        writable: bool,
        busy: bool,
        scope: codegg_protocol::document::DocumentScope,
        /// Owned LSP state so tests can seed panels through its public API.
        lsp: crate::editor_lsp::EditorLspState,
        /// Owned jumplist so tests seed it through its public API.
        jumplist: crate::document_session::Jumplist,
        changed_lines: &'a [codegg_protocol::git::GitLineRangeDto],
        breakpoints: &'a [u32],
        execution_line: Option<u32>,
    }

    fn defaults<'a>() -> Options<'a> {
        Options {
            status: "synced",
            notice: None,
            status_caveat: false,
            find_note: "",
            count_label: "",
            mode: EditorMode::Normal,
            buffer_focused: true,
            pending_prefix: EditorPrefix::Idle,
            command_active: false,
            command_line: "",
            command_selection: 0,
            search_active: false,
            search_line: "",
            search_count: 0,
            search_partial: false,
            selections: Vec::new(),
            search_matches: Vec::new(),
            history: (0, 0),
            history_cleared: false,
            writable: true,
            busy: false,
            scope: codegg_protocol::document::DocumentScope::Workspace,
            lsp: crate::editor_lsp::EditorLspState::default(),
            jumplist: crate::document_session::Jumplist::default(),
            changed_lines: &[],
            breakpoints: &[],
            execution_line: None,
        }
    }

    /// Seed a real history of `length` entries and park the cursor at `position`.
    fn seed_history(
        presentation: &mut TuiDocumentPresentation,
        (position, length): (usize, usize),
    ) {
        use codegg_document::{TextEdit, TextTransaction};
        for _ in 0..length {
            editor::push_undo(
                presentation,
                TextTransaction::new(vec![TextEdit::new(0..0, "x")]),
                TextTransaction::new(vec![TextEdit::new(0..1, "")]),
                1,
                0,
                Vec::new(),
            );
        }
        presentation.history_cursor = position.min(presentation.history.len());
    }

    /// Paint one editor frame and return rendered rows as plain text.
    fn render(
        text: &str,
        width: u16,
        height: u16,
        cursor: usize,
        options: Options<'_>,
    ) -> Vec<String> {
        let snapshot = DocumentBuffer::new(text).snapshot();
        let mut presentation = TuiDocumentPresentation {
            cursor_byte: cursor,
            selections: options.selections,
            search_line: options.search_line.to_string(),
            search_matches: options.search_matches.clone(),
            jumplist: options.jumplist,
            history_bound_cleared: options.history_cleared,
            ..TuiDocumentPresentation::default()
        };
        seed_history(&mut presentation, options.history);
        let lsp = &options.lsp;
        let completion = crate::editor_completion::EditorCompletionState::default();
        let mut highlight = crate::editor_highlight::EditorHighlight::default();
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| {
                EditorWidget {
                    changed_lines: options.changed_lines,
                    breakpoints: options.breakpoints,
                    execution_line: options.execution_line,
                    path: "src/lib.rs",
                    profile: "",
                    status: options.status,
                    status_caveat: options.status_caveat,
                    notice: options.notice,
                    find_note: options.find_note,
                    count_label: options.count_label,
                    mode: options.mode,
                    buffer_focused: options.buffer_focused,
                    pending_prefix: options.pending_prefix,
                    command_active: options.command_active,
                    command_line: options.command_line,
                    command_selection: options.command_selection,
                    search_active: options.search_active,
                    search_line: options.search_line,
                    search_count: options.search_count,
                    search_partial: options.search_partial,
                    scope: options.scope,
                    cursor_byte: presentation.cursor_byte,
                    writable: options.writable,
                    busy: options.busy,
                    snapshot: &snapshot,
                    lsp,
                    completion: &completion,
                    highlight: &mut highlight,
                    presentation: &mut presentation,
                    theme: Arc::new(Theme::default()),
                }
                .render(frame, Rect::new(0, 0, width, height));
            })
            .unwrap();
        let buffer = terminal.backend().buffer().clone();
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect()
    }

    fn render_assisted(
        text: &str,
        width: u16,
        height: u16,
        cursor: usize,
        view_scroll: Option<usize>,
        assist: &InlineAssistState,
    ) -> (ratatui::buffer::Buffer, TuiDocumentPresentation) {
        let region_applies = assist
            .region()
            .is_some_and(|region| region.applies_to(&region.document_id, region.document_revision));
        render_assisted_with(
            text,
            width,
            height,
            cursor,
            view_scroll,
            assist,
            region_applies,
        )
    }

    fn render_assisted_with(
        text: &str,
        width: u16,
        height: u16,
        cursor: usize,
        view_scroll: Option<usize>,
        assist: &InlineAssistState,
        region_applies: bool,
    ) -> (ratatui::buffer::Buffer, TuiDocumentPresentation) {
        let snapshot = DocumentBuffer::new(text).snapshot();
        let mut presentation = TuiDocumentPresentation {
            cursor_byte: cursor,
            view_scroll,
            ..TuiDocumentPresentation::default()
        };
        let lsp = crate::editor_lsp::EditorLspState::default();
        let completion = crate::editor_completion::EditorCompletionState::default();
        let mut highlight = crate::editor_highlight::EditorHighlight::default();
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| {
                EditorWidget {
                    changed_lines: &[],
                    breakpoints: &[],
                    execution_line: None,
                    path: "src/lib.rs",
                    profile: "",
                    status: "synced",
                    status_caveat: false,
                    notice: None,
                    find_note: "",
                    count_label: "",
                    mode: EditorMode::Normal,
                    buffer_focused: true,
                    pending_prefix: EditorPrefix::Idle,
                    command_active: false,
                    command_line: "",
                    command_selection: 0,
                    search_active: false,
                    search_line: "",
                    search_count: 0,
                    search_partial: false,
                    scope: codegg_protocol::document::DocumentScope::Workspace,
                    cursor_byte: presentation.cursor_byte,
                    writable: true,
                    busy: false,
                    snapshot: &snapshot,
                    lsp: &lsp,
                    completion: &completion,
                    highlight: &mut highlight,
                    presentation: &mut presentation,
                    theme: Arc::new(Theme::default()),
                }
                .render_with_inline_assist(
                    frame,
                    Rect::new(0, 0, width, height),
                    Some(assist),
                    region_applies,
                );
            })
            .unwrap();
        (terminal.backend().buffer().clone(), presentation)
    }

    fn generated_assist(document_revision: u64, anchor: u64, generated: &str) -> InlineAssistState {
        let mut assist = InlineAssistState::default();
        assist.begin_request(crate::editor_inline_assist::InlineAssistRequest {
            request_id: "request-1".to_string(),
            document_id: "document-1".to_string(),
            document_revision,
            generation: 1,
            anchor,
            instruction: "generate".to_string(),
        });
        let outcome = assist.apply_answer(
            &crate::editor_inline_assist::InlineAnswer {
                request_id: "request-1".to_string(),
                document_id: "document-1".to_string(),
                document_revision,
                outcome: codegg_protocol::core::EditorInlineOutcome::Generated {
                    model: "test-model".to_string(),
                    effort: None,
                    text: generated.to_string(),
                },
            },
            1,
        );
        assert_eq!(
            outcome,
            crate::editor_inline_assist::InlineAnswerOutcome::Accepted
        );
        assist
    }

    fn row_containing(buffer: &ratatui::buffer::Buffer, text: &str) -> usize {
        lines_of(buffer)
            .iter()
            .position(|row| row.contains(text))
            .unwrap_or_else(|| panic!("missing row {text:?}: {:?}", lines_of(buffer)))
    }

    fn lines_of(buffer: &ratatui::buffer::Buffer) -> Vec<String> {
        (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect()
    }

    fn paint(text: &str, width: u16, height: u16, cursor: usize) -> String {
        render(text, width, height, cursor, defaults()).join("\n")
    }

    /// Paint one frame into its raw buffer so tests can assert on colors.
    fn render_buffer(
        text: &str,
        width: u16,
        height: u16,
        cursor: usize,
        options: Options<'_>,
    ) -> ratatui::buffer::Buffer {
        let snapshot = DocumentBuffer::new(text).snapshot();
        let mut presentation = TuiDocumentPresentation {
            cursor_byte: cursor,
            selections: options.selections,
            search_line: options.search_line.to_string(),
            search_matches: options.search_matches.clone(),
            jumplist: options.jumplist,
            history_bound_cleared: options.history_cleared,
            ..TuiDocumentPresentation::default()
        };
        seed_history(&mut presentation, options.history);
        let lsp = &options.lsp;
        let completion = crate::editor_completion::EditorCompletionState::default();
        let mut highlight = crate::editor_highlight::EditorHighlight::default();
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| {
                EditorWidget {
                    changed_lines: options.changed_lines,
                    breakpoints: options.breakpoints,
                    execution_line: options.execution_line,
                    path: "src/lib.rs",
                    profile: "",
                    status: options.status,
                    status_caveat: options.status_caveat,
                    notice: options.notice,
                    find_note: options.find_note,
                    count_label: options.count_label,
                    mode: options.mode,
                    buffer_focused: options.buffer_focused,
                    pending_prefix: options.pending_prefix,
                    command_active: options.command_active,
                    command_line: options.command_line,
                    command_selection: options.command_selection,
                    search_active: options.search_active,
                    search_line: options.search_line,
                    search_count: options.search_count,
                    search_partial: options.search_partial,
                    scope: options.scope,
                    cursor_byte: presentation.cursor_byte,
                    writable: options.writable,
                    busy: options.busy,
                    snapshot: &snapshot,
                    lsp,
                    completion: &completion,
                    highlight: &mut highlight,
                    presentation: &mut presentation,
                    theme: Arc::new(Theme::default()),
                }
                .render(frame, Rect::new(0, 0, width, height));
            })
            .unwrap();
        terminal.backend().buffer().clone()
    }

    /// Relative luminance for asserting readable contrast rather than exact colors.
    fn luminance(color: ratatui::style::Color) -> f32 {
        let (r, g, b) = match color {
            ratatui::style::Color::Rgb(r, g, b) => (r, g, b),
            ratatui::style::Color::Reset => return 1.0,
            _ => return 1.0,
        };
        (0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b)) / 255.0
    }

    #[derive(Debug, Clone, Copy)]
    struct CellStyle {
        fg: ratatui::style::Color,
        bg: ratatui::style::Color,
        modifier: Modifier,
    }

    fn body_style(buffer: &ratatui::buffer::Buffer, row: u16, column: u16) -> CellStyle {
        let cell = &buffer[(4 + column, row + 1)];
        CellStyle {
            fg: cell.fg,
            bg: cell.bg,
            modifier: cell.modifier,
        }
    }

    /// Buffer row of the editor's single chrome row.
    const fn banner_row(height: u16) -> u16 {
        height - 2
    }

    /// Every painted body cell in reading order; avoids pinning layout coordinates.
    fn body_cells(buffer: &ratatui::buffer::Buffer, height: u16) -> Vec<CellStyle> {
        let mut cells = Vec::new();
        for y in 1..height.saturating_sub(2) {
            for x in TEXT_X..buffer.area.width.saturating_sub(1) {
                let cell = &buffer[(x, y)];
                cells.push(CellStyle {
                    fg: cell.fg,
                    bg: cell.bg,
                    modifier: cell.modifier,
                });
            }
        }
        cells
    }

    /// Left edge of text columns: block inner edge plus the 3-column gutter.
    const TEXT_X: u16 = 4;

    /// Buffer row of the editor's single chrome row.
    const fn readout_row(height: u16) -> u16 {
        height - 2
    }

    fn selection_over(
        snapshot: &codegg_document::DocumentSnapshot,
        byte_range: std::ops::Range<usize>,
    ) -> crate::helix_selection::Selection<editor::EditorPoint> {
        crate::helix_selection::Selection {
            anchor: editor::EditorPoint {
                byte: byte_range.start,
                line: editor::cursor_line(snapshot, byte_range.start),
            },
            head: editor::EditorPoint {
                byte: byte_range.end,
                line: editor::cursor_line(snapshot, byte_range.end),
            },
            mode: crate::helix_selection::SelectionMode::Char,
            growing: false,
        }
    }

    /// A held line selection over `line_index`; row-level, so empty lines work.
    fn line_selection_over(
        snapshot: &codegg_document::DocumentSnapshot,
        line_index: usize,
    ) -> crate::helix_selection::Selection<editor::EditorPoint> {
        let byte = editor::line_start(snapshot, line_index).unwrap_or(0);
        crate::helix_selection::Selection {
            anchor: editor::EditorPoint {
                byte,
                line: line_index,
            },
            head: editor::EditorPoint {
                byte,
                line: line_index,
            },
            mode: crate::helix_selection::SelectionMode::Line,
            growing: false,
        }
    }

    /// `x` on an empty line must still look selected; a byte-range-only renderer
    /// paints nothing for a blank line.
    #[test]
    fn a_line_selection_paints_an_empty_row_across_its_whole_width() {
        let theme = Theme::default();
        let snapshot = DocumentBuffer::new("alpha\n\nbeta").snapshot();
        let buffer = render_buffer(
            "alpha\n\nbeta",
            30,
            8,
            0,
            Options {
                buffer_focused: false,
                selections: vec![line_selection_over(&snapshot, 1)],
                ..defaults()
            },
        );
        let row = 1;
        let painted = (0..20)
            .map(|column| body_style(&buffer, row, column))
            .filter(|style| style.bg == theme.selection)
            .count();
        assert!(
            painted >= 10,
            "the empty row must carry the selection background across its \
             width, got {painted} tinted cells: {buffer:?}"
        );
        let untouched = (0..5)
            .map(|column| body_style(&buffer, 0, column))
            .filter(|style| style.bg == theme.selection)
            .count();
        assert_eq!(
            untouched, 0,
            "a line that is not selected must not be tinted: {buffer:?}"
        );
    }

    #[test]
    fn a_character_selection_still_highlights_only_its_bytes() {
        let theme = Theme::default();
        let snapshot = DocumentBuffer::new("alpha beta").snapshot();
        let buffer = render_buffer(
            "alpha beta",
            30,
            8,
            5,
            Options {
                buffer_focused: false,
                selections: vec![selection_over(&snapshot, 0..5)],
                ..defaults()
            },
        );
        let selected = (0..10)
            .map(|column| body_style(&buffer, 0, column))
            .filter(|style| style.bg == theme.selection)
            .count();
        assert_eq!(
            selected, 5,
            "a character selection tints its own bytes and nothing else: \
             {buffer:?}"
        );
    }

    #[test]
    fn every_members_highlight_is_painted_not_just_the_primarys() {
        let theme = Theme::default();
        let snapshot = DocumentBuffer::new("alpha beta gamma").snapshot();
        let buffer = render_buffer(
            "alpha beta gamma",
            30,
            8,
            5,
            Options {
                buffer_focused: false,
                selections: vec![
                    selection_over(&snapshot, 0..1),
                    selection_over(&snapshot, 6..10),
                ],
                ..defaults()
            },
        );
        assert_eq!(
            body_style(&buffer, 0, 0).bg,
            theme.selection,
            "the primary's member paints"
        );
        assert_eq!(
            body_style(&buffer, 0, 6).bg,
            theme.selection,
            "an extra member paints too, or the reader cannot see how many \
             selections `d` is about to destroy"
        );
        assert_ne!(
            body_style(&buffer, 0, 3).bg,
            theme.selection,
            "a byte outside every member stays untinted"
        );
    }

    #[test]
    fn an_extra_head_is_marked_differently_from_the_cursor() {
        let theme = Theme::default();
        let snapshot = DocumentBuffer::new("alpha beta gamma").snapshot();
        let mut extra = selection_over(&snapshot, 6..10);
        extra.head = editor::EditorPoint { byte: 10, line: 0 };
        let buffer = render_buffer(
            "alpha beta gamma",
            30,
            8,
            0,
            Options {
                buffer_focused: false,
                selections: vec![selection_over(&snapshot, 0..1), extra],
                ..defaults()
            },
        );
        let cursor = body_style(&buffer, 0, 0);
        let head = body_style(&buffer, 0, 10);
        assert_eq!(cursor.bg, theme.foreground, "the cursor is reverse video");
        assert_eq!(
            head.bg, theme.primary,
            "an extra head carries the accent background"
        );
        assert_ne!(
            cursor.bg, head.bg,
            "a reader who cannot tell a cursor from an extra has no way to \
             know where the keyboard is"
        );
    }

    #[test]
    fn inline_prompt_band_splices_below_cursor_and_preserves_document_rows() {
        let text = (0..20)
            .map(|line| format!("line{line}\n"))
            .collect::<String>();
        let baseline_assist = InlineAssistState::default();
        let (baseline, baseline_presentation) =
            render_assisted(&text, 80, 20, 0, None, &baseline_assist);
        let mut assist = InlineAssistState::default();
        assist.open_field().set_instruction("ask".to_string());
        let (rendered, presentation) = render_assisted(&text, 80, 20, 0, None, &assist);
        let rows = lines_of(&rendered);
        let cursor_row = row_containing(&rendered, "line0");
        let band_row = row_containing(&rendered, "inline [INS]");
        let band_height = 4;

        assert_eq!(band_row, cursor_row + 1, "the band follows its cursor line");
        assert_eq!(
            rendered[(1, band_row as u16)].symbol(),
            "┌",
            "the border starts at the text area's left edge, including the gutter"
        );
        assert_eq!(
            rendered[(78, band_row as u16)].symbol(),
            "┐",
            "the band spans the complete text-area width"
        );
        assert_eq!(
            row_containing(&rendered, "line1"),
            row_containing(&baseline, "line1") + band_height,
            "the next document line moves down by the full band height"
        );
        for line in 1..=12 {
            assert_eq!(
                row_containing(&rendered, &format!("line{line}")),
                row_containing(&baseline, &format!("line{line}")) + band_height,
                "document row {line} remains visible below the inserted band"
            );
        }
        assert_eq!(
            baseline_presentation.visible_lines,
            presentation.visible_lines + band_height,
            "the field reserves its rows from the document viewport"
        );
        assert_eq!(baseline_presentation.view_scroll, presentation.view_scroll);
        assert!(rows.join("\n").contains("inherit"), "choices are painted");

        let instruction_row = row_containing(&rendered, "ask");
        let ask_end = rows[instruction_row].find("ask").unwrap() + "ask".len();
        let caret_column = unicode_width::UnicodeWidthStr::width(&rows[instruction_row][..ask_end]);
        assert_eq!(
            rendered[(caret_column as u16, instruction_row as u16)].bg,
            Theme::default().primary,
            "the block caret remains visible"
        );
    }

    #[test]
    fn inline_prompt_band_keeps_every_gutter_number_on_its_shifted_line() {
        let text = (0..40)
            .map(|line| format!("line{line:02}\n"))
            .collect::<String>();
        let mut assist = InlineAssistState::default();
        assist
            .open_field()
            .set_instruction("alpha\nbravo\ncharlie".to_string());
        let cursor = text.find("line20").expect("line 20");
        let (rendered, _) = render_assisted(&text, 100, 24, cursor, None, &assist);
        let rows = lines_of(&rendered);
        let cursor_row = row_containing(&rendered, "line20");
        let band_row = row_containing(&rendered, "inline [INS]");
        let band_height = 6;

        assert_eq!(band_row, cursor_row + 1, "the band follows its cursor line");
        for offset in 0..4 {
            let number = 21 + offset;
            let row = row_containing(&rendered, &format!("line{number}"));
            assert_eq!(
                row,
                band_row + band_height + offset,
                "line{number} is shifted by the band's full height"
            );
            let gutter = format!("{} ", number + 1);
            let number_at = rows[row]
                .find(&gutter)
                .unwrap_or_else(|| panic!("no gutter for line{number}: {}", rows[row]));
            let text_at = rows[row].find(&format!("line{number}")).expect("text");
            assert!(
                number_at < text_at,
                "the number and its text share the shifted row: {}",
                rows[row]
            );
        }
    }

    #[test]
    fn inline_prompt_band_fits_below_the_last_document_line() {
        let text = "first\nlast";
        let mut assist = InlineAssistState::default();
        assist.open_field().set_instruction("ask".to_string());
        let (rendered, _) =
            render_assisted(text, 50, 12, text.find("last").unwrap(), None, &assist);
        let last_row = row_containing(&rendered, "last");
        let band_row = row_containing(&rendered, "inline [INS]");
        assert_eq!(band_row, last_row + 1);
        assert_eq!(rendered[(1, band_row as u16)].symbol(), "┌");
        assert_eq!(rendered[(48, band_row as u16)].symbol(), "┐");
    }

    #[test]
    fn inline_prompt_band_is_omitted_when_it_cannot_leave_a_document_row() {
        let mut assist = InlineAssistState::default();
        assist.open_field().set_instruction("ask".to_string());
        let (rendered, _) = render_assisted("first\nlast", 50, 7, 0, None, &assist);
        let rows = lines_of(&rendered);
        assert!(!rows.join("\n").contains("inline [INS]"));
        assert!(!rows.join("\n").contains("inherit"));
        assert!(rows.join("\n").contains("first"));
    }

    #[test]
    fn inline_generation_uses_the_existing_disclosure_slot() {
        let mut assist = InlineAssistState::default();
        assist.begin_request(crate::editor_inline_assist::InlineAssistRequest {
            request_id: "request-1".to_string(),
            document_id: "document-1".to_string(),
            document_revision: 0,
            generation: 1,
            anchor: 0,
            instruction: "generate".to_string(),
        });
        let (rendered, _) = render_assisted("alpha", 120, 12, 0, None, &assist);
        assert!(lines_of(&rendered)[10].contains("generating"));
    }

    #[test]
    fn inline_region_splices_after_its_anchor_without_changing_document_offsets() {
        let text = "first\nanchor\nbelow\nlast";
        let snapshot = DocumentBuffer::new(text).snapshot();
        let anchor = text.find("anchor").unwrap();
        let assist = generated_assist(
            snapshot.revision().get(),
            anchor as u64,
            "draft-one\ndraft-two",
        );
        let (baseline, _) =
            render_assisted(text, 60, 14, anchor, Some(0), &InlineAssistState::default());
        let (rendered, presentation) = render_assisted(text, 60, 14, anchor, Some(0), &assist);
        let (without_menu, _) = render_assisted(text, 60, 14, anchor + 1, Some(0), &assist);
        assert_eq!(
            row_containing(&without_menu, "below"),
            row_containing(&baseline, "below") + 2
        );
        assert_eq!(
            row_containing(&rendered, "last"),
            row_containing(&without_menu, "last"),
            "the review menu does not move the document's rows"
        );
        assert_eq!(
            row_containing(&rendered, "draft-one") + 1,
            row_containing(&rendered, "draft-two")
        );
        assert_eq!(presentation.visible_lines, 9);
        assert_eq!(presentation.view_scroll, Some(0));
        assert_eq!(presentation.cursor_byte, anchor);
        assert_eq!(snapshot.len_bytes(), text.len());
        let anchor_row = row_containing(&rendered, "anchor");
        let rows = lines_of(&rendered);
        let anchor_text_start = rows[anchor_row].find("anchor").unwrap();
        let ordinary_column =
            unicode_width::UnicodeWidthStr::width(&rows[anchor_row][..anchor_text_start + 1]);
        assert_eq!(
            rendered[(ordinary_column as u16, anchor_row as u16)].fg,
            baseline[(ordinary_column as u16, anchor_row as u16)].fg
        );
        let region_row = row_containing(&rendered, "draft-one");
        assert_eq!(
            rendered[(3, region_row as u16)].bg,
            Theme::default().primary
        );
    }

    #[test]
    fn a_region_that_no_longer_applies_is_neither_drawn_nor_reviewable() {
        let text = "first\nanchor\nbelow\nlast";
        let anchor = text.find("anchor").unwrap();
        let assist = generated_assist(0, anchor as u64, "draft-one");
        let (drawn, _) = render_assisted_with(text, 60, 14, anchor, Some(0), &assist, true);
        let (stale, _) = render_assisted_with(text, 60, 14, anchor, Some(0), &assist, false);
        assert!(
            lines_of(&drawn).join("\n").contains("draft-one"),
            "a region that applies is drawn"
        );
        assert!(
            !lines_of(&stale).join("\n").contains("draft-one"),
            "a region that no longer applies to the document is not drawn"
        );
        assert!(
            !lines_of(&stale).join("\n").contains("[a] accept"),
            "a region that no longer applies opens no review menu"
        );
    }

    #[test]
    fn inline_region_height_is_clamped_to_leave_document_visible() {
        let text = (0..20)
            .map(|line| format!("line{line}\n"))
            .collect::<String>();
        let snapshot = DocumentBuffer::new(&text).snapshot();
        let generated = (0..30)
            .map(|line| format!("pending{line}"))
            .collect::<Vec<_>>()
            .join("\n");
        let assist = generated_assist(snapshot.revision().get(), 0, &generated);
        let (rendered, presentation) = render_assisted(&text, 50, 10, 0, Some(0), &assist);
        let (without_menu, _) = render_assisted(&text, 50, 10, 1, Some(0), &assist);
        let markers = (0..rendered.area.height)
            .filter(|row| {
                (0..rendered.area.width).any(|column| rendered[(column, *row)].symbol() == "▎")
            })
            .count();
        assert_eq!(markers, 6);
        assert_eq!(presentation.visible_lines, 1);
        assert!(
            lines_of(&without_menu)
                .iter()
                .any(|row| row.contains("line0")),
            "the clamped region leaves a document row visible"
        );
    }

    #[test]
    fn the_review_menu_opens_at_the_cursor_and_closes_when_the_cursor_leaves_the_region() {
        let text = "first\nanchor\nbelow";
        let snapshot = DocumentBuffer::new(text).snapshot();
        let anchor = text.find("anchor").unwrap();
        let assist = generated_assist(snapshot.revision().get(), anchor as u64, "draft");
        let (inside, _) = render_assisted(text, 60, 14, anchor, Some(0), &assist);
        let rows = lines_of(&inside);
        assert!(
            rows.iter().any(|row| row.contains("[a] accept")),
            "the menu opens when the cursor is in the region: {rows:?}"
        );
        assert_eq!(
            row_containing(&inside, "[a] accept"),
            row_containing(&inside, "anchor") + 2,
            "the menu is drawn below the region it reviews: {rows:?}"
        );
        assert!(
            rows.iter().any(|row| row.contains("draft")),
            "the menu never hides the payload it reviews: {rows:?}"
        );
        let (outside, _) = render_assisted(text, 60, 14, anchor + 1, Some(0), &assist);
        assert!(
            !lines_of(&outside)
                .iter()
                .any(|row| row.contains("[a] accept")),
            "the menu closes when the cursor leaves the region"
        );
    }

    #[test]
    fn the_review_menu_flips_above_the_cursor_when_the_row_below_leaves_the_area() {
        let area = Rect::new(0, 0, 40, 10);
        let placement = super::inline_menu_placement(area, 5, 10, 8, 30, 1).expect("a placement");
        assert_eq!(placement.y, 8, "the menu flips above the cursor");
        assert_eq!(placement.x, 6, "the menu stays to the right of the cursor");
    }

    #[test]
    fn the_review_menu_clamps_to_the_left_edge_rather_than_leaving_the_area() {
        let area = Rect::new(0, 0, 40, 10);
        let placement = super::inline_menu_placement(area, 20, 5, 4, 30, 1).expect("a placement");
        assert_eq!(placement.x, 0, "the menu is clamped at the left edge");
        assert!(
            placement.x + placement.width <= area.x + area.width,
            "the menu never leaves the text area"
        );
        assert!(
            placement.y + placement.height <= area.y + area.height,
            "the menu never leaves the text area"
        );
    }

    #[test]
    fn renders_line_numbers_and_the_line_content() {
        let joined = paint("alpha\nbeta\ngamma", 30, 8, 0);
        assert!(joined.contains("alpha"), "{joined}");
        assert!(joined.contains("beta"), "{joined}");
        assert!(joined.contains("gamma"), "{joined}");
        assert!(
            !joined.contains("ln 1"),
            "the line number is gone from the chrome: {joined}"
        );
    }

    #[test]
    fn the_viewport_shows_only_the_visible_window() {
        let text = (0..50).map(|i| format!("line{i}\n")).collect::<String>();
        let joined = paint(&text, 30, 8, 0);
        assert!(joined.contains("line0"), "{joined}");
        assert!(
            !joined.contains("line20"),
            "must not render off-screen lines: {joined}"
        );
    }

    #[test]
    fn moving_the_cursor_scrolls_the_viewport() {
        let text = (0..50).map(|i| format!("line{i}\n")).collect::<String>();
        let offset = text.find("line40").unwrap();
        let joined = paint(&text, 30, 8, offset);
        assert!(joined.contains("line40"), "{joined}");
    }

    #[test]
    fn a_read_only_attachment_says_so() {
        // Scope badge sits before the advisory so it survives narrow truncation.
        let joined = render(
            "content",
            60,
            8,
            0,
            Options {
                writable: false,
                status: "read-only",
                ..defaults()
            },
        )
        .join("\n");
        assert!(joined.contains("read-only"), "{joined}");
        assert!(joined.contains("edits refused"), "{joined}");
    }

    /// The scope badge is always rendered and changes with the scope.
    #[test]
    fn the_status_row_always_names_the_authority_root() {
        for (scope, expected) in [
            (
                codegg_protocol::document::DocumentScope::Workspace,
                "[project]",
            ),
            (
                codegg_protocol::document::DocumentScope::GlobalAgent,
                "[global]",
            ),
        ] {
            let joined = render(
                "content",
                60,
                8,
                0,
                Options {
                    scope,
                    ..defaults()
                },
            )
            .join("\n");
            assert!(
                joined.contains(expected),
                "{scope:?} must show {expected}:\n{joined}"
            );
            let other = if expected == "[project]" {
                "[global]"
            } else {
                "[project]"
            };
            assert!(
                !joined.contains(other),
                "{scope:?} must not show {other}:\n{joined}"
            );
        }
    }

    /// The chrome row's text: the row inside the bottom border.
    fn banner(lines: &[String]) -> String {
        lines.iter().rev().nth(1).cloned().unwrap_or_default()
    }

    #[test]
    fn normal_mode_badge_is_on_the_bottom_chrome_row() {
        let row = banner(&render(
            "content",
            60,
            8,
            0,
            Options {
                mode: EditorMode::Normal,
                ..defaults()
            },
        ));
        assert!(row.contains("NOR"), "{row}");
    }

    #[test]
    fn insert_mode_badge_is_on_the_bottom_chrome_row() {
        let row = banner(&render(
            "content",
            60,
            8,
            0,
            Options {
                mode: EditorMode::Insert,
                ..defaults()
            },
        ));
        assert!(row.contains("INS"), "{row}");
    }

    #[test]
    fn select_mode_badge_is_on_the_bottom_chrome_row() {
        let row = banner(&render(
            "content",
            60,
            8,
            0,
            Options {
                mode: EditorMode::Select,
                ..defaults()
            },
        ));
        assert!(row.contains("SEL"), "{row}");
    }

    #[test]
    fn mode_badge_keeps_the_path_and_modal_input_next_to_it() {
        let path_row = banner(&render("content", 60, 8, 0, defaults()));
        assert!(path_row.contains("NOR src/lib.rs"), "{path_row}");

        let command_row = banner(&render(
            "content",
            60,
            8,
            0,
            Options {
                command_active: true,
                command_line: "wq",
                ..defaults()
            },
        ));
        assert!(command_row.contains("NOR :wq_"), "{command_row}");

        let search_row = banner(&render(
            "content",
            60,
            8,
            0,
            Options {
                search_active: true,
                search_line: "needle",
                ..defaults()
            },
        ));
        assert!(search_row.contains("NOR /needle_"), "{search_row}");
    }

    #[test]
    fn mode_badge_names_the_mode_and_is_never_muted() {
        let theme = Theme::default();
        let normal = render_buffer("content", 60, 8, 0, defaults());
        let normal_badge = &normal[(1, 6)];
        assert_eq!(normal_badge.symbol(), "N");
        assert_eq!(normal_badge.fg, theme.foreground);
        assert!(normal_badge.modifier.contains(Modifier::BOLD));

        // The badge shows buffer mode, not keyboard focus; a dialog can take focus without changing mode.
        let unfocused = render_buffer(
            "content",
            60,
            8,
            0,
            Options {
                buffer_focused: false,
                ..defaults()
            },
        );
        assert_eq!(unfocused[(1, 6)].fg, theme.foreground);

        let inserting = render_buffer(
            "content",
            60,
            8,
            0,
            Options {
                mode: EditorMode::Insert,
                ..defaults()
            },
        );
        assert_eq!(inserting[(1, 6)].fg, theme.primary);

        let selecting = render_buffer(
            "content",
            60,
            8,
            0,
            Options {
                mode: EditorMode::Select,
                ..defaults()
            },
        );
        assert_eq!(selecting[(1, 6)].fg, theme.warning);
    }

    #[test]
    fn a_surfaced_notice_replaces_the_status_line_and_appends_the_pending_prefix() {
        let lines = render(
            "content",
            60,
            8,
            0,
            Options {
                notice: Some("edit queue is full"),
                pending_prefix: EditorPrefix::Goto,
                ..defaults()
            },
        );
        let banner = banner(&lines);
        assert!(banner.contains("edit queue is full"), "{banner}");
        assert!(
            !banner.contains("synced"),
            "banner status is replaced: {banner}"
        );
        assert!(
            banner.contains("edit queue is full g"),
            "banner and pending prefix share the row: {banner}"
        );
    }

    #[test]
    fn a_clean_status_shows_in_the_banner() {
        let lines = render("content", 60, 8, 0, defaults());
        let banner = banner(&lines);
        assert!(banner.contains("synced"), "{banner}");
    }

    /// The two "cursor did not move" reasons must be distinct on screen and silent when find lands.
    #[test]
    fn the_find_disclosure_distinguishes_absent_from_bounded_and_is_silent_on_success() {
        let cases = [
            (FindNote::None, false, false),
            (FindNote::Absent('z'), true, false),
            (FindNote::Bounded('z'), true, true),
        ];
        for (note, expect_visible, expect_bound) in cases {
            let lines = render(
                "content",
                60,
                8,
                0,
                Options {
                    find_note: &note.label(),
                    ..defaults()
                },
            );
            let banner = banner(&lines);
            if expect_visible {
                assert!(
                    banner.contains('z'),
                    "the note must name the target: {banner}"
                );
            } else {
                assert!(
                    !banner.contains('z'),
                    "a landed find must leave the row clean: {banner}"
                );
            }
            assert_eq!(
                banner.contains("MiB"),
                expect_bound,
                "only the bounded note states the bound: {banner}"
            );
        }

        assert_ne!(
            FindNote::Absent('z').label(),
            FindNote::Bounded('z').label()
        );
    }

    /// Armed `f` and the disclosure share one row, indicator first.
    #[test]
    fn the_find_disclosure_and_the_pending_prefix_share_the_banner_row() {
        let lines = render(
            "content",
            60,
            8,
            0,
            Options {
                find_note: &FindNote::Absent('z').label(),
                pending_prefix: EditorPrefix::FindNext,
                ..defaults()
            },
        );
        let row = banner(&lines);
        let text = row.trim_end().trim_end_matches('│').trim_end();
        assert!(
            text.ends_with(" f"),
            "the pending indicator is last on the row: {text:?}"
        );
        let note_at = text
            .find("no 'z'")
            .expect("the disclosure must render on the same row");
        assert!(
            note_at < text.len() - 1,
            "the note precedes the pending indicator: {text:?}"
        );
    }

    /// Modal lines own the banner and suppress the note.
    #[test]
    fn an_open_modal_line_suppresses_the_find_disclosure() {
        let note = FindNote::Absent('z').label();

        let lines = render(
            "content",
            60,
            8,
            0,
            Options {
                command_active: true,
                command_line: "wq",
                find_note: &note,
                ..defaults()
            },
        );
        let row = banner(&lines);
        assert!(row.contains(":wq"), "the `:` line owns the banner: {row}");
        assert!(
            !row.contains("no 'z'"),
            "a stale find note must not sit on the `:` line: {row}"
        );

        let lines = render(
            "content",
            60,
            8,
            0,
            Options {
                search_active: true,
                search_line: "target",
                find_note: &note,
                ..defaults()
            },
        );
        let row = banner(&lines);
        assert!(
            row.contains("/target"),
            "the `/` line owns the banner: {row}"
        );
        assert!(
            !row.contains("no 'z'"),
            "a stale find note must not sit on the `/` line: {row}"
        );
    }

    #[test]
    fn a_conflict_draft_is_visible_in_the_banner() {
        let joined = render(
            "content",
            60,
            8,
            0,
            Options {
                status: "disk conflict \u{2014} draft kept",
                status_caveat: true,
                ..defaults()
            },
        )
        .join("\n");
        assert!(joined.contains("disk conflict"), "{joined}");
        assert!(joined.contains("draft kept"), "{joined}");
    }

    #[test]
    fn a_gone_document_says_the_draft_is_kept() {
        let joined = render(
            "content",
            60,
            8,
            0,
            Options {
                status: "document gone \u{2014} draft kept",
                status_caveat: true,
                ..defaults()
            },
        )
        .join("\n");
        assert!(joined.contains("document gone"), "{joined}");
        assert!(joined.contains("draft kept"), "{joined}");
    }

    #[test]
    fn a_disconnected_transport_says_the_draft_is_kept() {
        let joined = render(
            "content",
            60,
            8,
            0,
            Options {
                status: "disconnected \u{2014} draft kept",
                status_caveat: true,
                ..defaults()
            },
        )
        .join("\n");
        assert!(joined.contains("disconnected"), "{joined}");
    }

    #[test]
    fn an_empty_document_renders_a_placeholder() {
        let joined = paint("", 30, 8, 0);
        assert!(joined.contains("empty document"), "{joined}");
    }

    #[test]
    fn a_narrow_area_does_not_panic() {
        for (width, height) in [(1u16, 1u16), (1, 10), (10, 1), (2, 2), (3, 3)] {
            let lines = render("abc\ndef", width, height, 1, defaults());
            assert_eq!(lines.len(), height as usize, "{width}x{height}");
        }
    }

    #[test]
    fn a_very_long_line_is_truncated_to_the_viewport() {
        let text = "x".repeat(5000);
        let lines = render(&text, 30, 8, 0, defaults());
        let widest = lines
            .iter()
            .map(|line| line.trim_end().chars().count())
            .max()
            .unwrap_or(0);
        assert!(
            widest <= 30,
            "per-frame render must stay viewport-bounded: {widest}"
        );
    }

    #[test]
    fn per_frame_work_is_bounded_by_the_viewport_not_the_document() {
        let text = (0..20_000)
            .map(|i| format!("line{i}\n"))
            .collect::<String>();
        let lines = render(&text, 40, 10, 0, defaults());
        let visible = lines.iter().filter(|line| line.contains("line")).count();
        assert!(
            visible <= 10,
            "at most one row per viewport line: {visible}"
        );
        assert!(lines.iter().any(|line| line.contains("line0")));
    }

    fn mib_of_x(megabytes: usize) -> String {
        "x".repeat(megabytes * 1024 * 1024)
    }

    /// Deterministic frame input cost for `text`, matching `measure_frame_cost`.
    fn frame_cost(text: &str, first_line: usize, visible_lines: usize) -> crate::editor::FrameCost {
        let snapshot = DocumentBuffer::new(text).snapshot();
        crate::editor::measure_frame_cost(&snapshot, first_line, visible_lines)
    }

    #[test]
    fn a_1mib_single_line_renders_a_marked_prefix_within_budget() {
        let text = mib_of_x(1);
        let cost = frame_cost(&text, 0, 24);
        assert!(
            cost.total_bytes <= crate::editor::MAX_FRAME_SOURCE_BYTES,
            "frame cost {} exceeds 256 KiB",
            cost.total_bytes
        );
        assert_eq!(cost.truncated_lines, 1);

        let joined = paint(&text, 80, 24, 0);
        assert!(
            joined.contains("too long"),
            "a truncated line must be visibly marked, got:\n{joined}"
        );
        for line in joined.lines() {
            assert!(
                line.chars().count() <= 80,
                "every row stays viewport-bounded: {line:?}"
            );
        }
    }

    #[test]
    fn cursor_at_the_far_right_of_a_huge_line_stays_bounded_and_marked() {
        let text = mib_of_x(1);
        let cursor = text.len();
        let cost = frame_cost(&text, 0, 24);
        assert!(cost.total_bytes <= crate::editor::MAX_FRAME_SOURCE_BYTES);

        let joined = paint(&text, 80, 24, cursor);
        assert!(
            joined.contains("too long"),
            "far-right cursor on a huge line must stay marked, got:\n{joined}"
        );
    }

    #[test]
    fn cursor_in_the_middle_of_a_huge_line_stays_bounded_and_marked() {
        let text = mib_of_x(2);
        let joined = paint(&text, 80, 24, text.len() / 2);
        assert!(
            joined.contains("too long"),
            "mid-line cursor on a huge line must stay marked, got:\n{joined}"
        );
        let cost = frame_cost(&text, 0, 24);
        assert!(cost.total_bytes <= crate::editor::MAX_FRAME_SOURCE_BYTES);
    }

    #[test]
    fn a_viewport_of_huge_lines_stays_within_the_frame_budget() {
        let text = (0..30)
            .map(|_| "y".repeat(1024 * 1024))
            .collect::<Vec<_>>()
            .join("\n");
        let cost = frame_cost(&text, 0, 30);
        assert!(
            cost.total_bytes <= crate::editor::MAX_FRAME_SOURCE_BYTES,
            "30 huge lines must cost at most 256 KiB, got {}",
            cost.total_bytes
        );
        let joined = paint(&text, 80, 24, 0);
        assert!(
            joined.contains("too long"),
            "a frame of huge lines must be marked, got:\n{joined}"
        );
    }

    #[test]
    fn a_1x1_terminal_with_a_huge_line_does_not_panic_and_marks() {
        let text = mib_of_x(1);
        let lines = render(&text, 1, 1, 0, defaults());
        assert_eq!(lines.len(), 1);
        let cost = frame_cost(&text, 0, 1);
        assert!(cost.total_bytes <= crate::editor::MAX_FRAME_SOURCE_BYTES);
    }

    #[test]
    fn tabs_and_wide_unicode_inside_the_budget_render_exactly() {
        let text = "a\tb汉e\u{301}f";
        let joined = paint(text, 40, 8, 0);
        assert!(joined.contains('a'), "{joined}");
        assert!(joined.contains('b'), "{joined}");
        assert!(joined.contains('汉'), "{joined}");
        assert!(!joined.contains("too long"), "{joined}");
        let cost = frame_cost(text, 0, 8);
        assert_eq!(cost.truncated_lines, 0);
    }

    #[test]
    fn the_gutter_width_does_not_change_as_the_cursor_moves() {
        let text = (0..120).map(|i| format!("line{i}\n")).collect::<String>();
        let content_column = |rendered: &str| {
            rendered
                .lines()
                .filter(|line| line.trim_start().starts_with("line"))
                .map(|line| line.len() - line.trim_start().len())
                .min()
                .unwrap_or(usize::MAX)
        };
        let first = paint(&text, 40, 10, 0);
        let middle = text.find("line60").unwrap();
        let later = paint(&text, 40, 10, middle);
        assert_eq!(
            content_column(&first),
            content_column(&later),
            "gutter must not jitter as the cursor moves"
        );
    }

    #[test]
    fn the_title_carries_nothing() {
        let joined = render("content", 60, 8, 0, defaults()).join("\n");
        let title = joined.lines().next().unwrap_or_default();
        assert!(!title.contains("NOR"), "{title}");
        assert!(!title.contains("INS"), "{title}");
        assert!(!title.contains("NORMAL"), "{title}");
        assert!(!title.contains("INSERT"), "{title}");
        assert!(!title.contains("composer"), "{title}");
        assert!(!title.contains("buffer"), "{title}");
    }

    #[test]
    fn a_busy_operation_is_marked_in_the_status_row() {
        let joined = render(
            "content",
            60,
            8,
            0,
            Options {
                busy: true,
                ..defaults()
            },
        )
        .join("\n");
        assert!(joined.contains("working"), "{joined}");
    }

    /// The chrome row's armed prefix indicator (the only primary+bold styled text).
    /// Text search cannot identify it because badge and status share its glyphs.
    fn armed_indicator(buffer: &ratatui::buffer::Buffer, height: u16) -> String {
        let theme = Theme::default();
        let row = banner_row(height);
        let mode_badge_start = (0..buffer.area.width.saturating_sub(2)).find(|x| {
            buffer[(*x, row)].symbol() == "N"
                && buffer[(*x + 1, row)].symbol() == "O"
                && buffer[(*x + 2, row)].symbol() == "R"
        });
        let indicator_start = mode_badge_start.map_or(0, |x| x + 3);
        let mut text = String::new();
        for x in indicator_start..buffer.area.width {
            let cell = &buffer[(x, row)];
            if cell.fg == theme.primary && cell.modifier.contains(Modifier::BOLD) {
                text.push_str(cell.symbol());
            }
        }
        text.trim().to_string()
    }

    /// Every armed prefix renders distinctly; an idle editor has no pending indicator.
    #[test]
    fn every_pending_prefix_renders_distinctly_and_idle_has_no_prefix_indicator() {
        let mut seen: Vec<(EditorPrefix, String)> = Vec::new();
        for prefix in [
            EditorPrefix::Idle,
            EditorPrefix::Goto,
            EditorPrefix::Space,
            EditorPrefix::OpenBracket,
            EditorPrefix::CloseBracket,
            EditorPrefix::FindNext,
            EditorPrefix::FindPrevious,
            EditorPrefix::FindTillNext,
            EditorPrefix::FindTillPrevious,
            EditorPrefix::Match,
            EditorPrefix::MatchArg(editor::MatchArg::SurroundAdd),
            EditorPrefix::MatchArg(editor::MatchArg::SurroundDelete),
            EditorPrefix::MatchArg(editor::MatchArg::SurroundReplaceFrom),
            EditorPrefix::MatchArg(editor::MatchArg::SurroundReplaceTo('(')),
            EditorPrefix::MatchArg(editor::MatchArg::AroundObject),
            EditorPrefix::MatchArg(editor::MatchArg::InnerObject),
        ] {
            let buffer = render_buffer(
                "content",
                60,
                8,
                0,
                Options {
                    pending_prefix: prefix,
                    ..defaults()
                },
            );
            let banner = banner(&lines_of(&buffer));
            let indicator = armed_indicator(&buffer, 8);
            if prefix == EditorPrefix::Idle {
                assert!(
                    indicator.is_empty(),
                    "an idle editor must not show a pending-prefix indicator: {banner:?}"
                );
            } else {
                assert_eq!(
                    indicator,
                    prefix.display().as_ref(),
                    "{prefix:?} must render its own indicator, not another one: {banner:?}"
                );
            }
            for (earlier, earlier_banner) in &seen {
                assert_ne!(
                    earlier_banner, &banner,
                    "{earlier:?} and {prefix:?} render identically"
                );
            }
            seen.push((prefix, banner));
        }
    }

    fn render_with_lsp(
        text: &str,
        width: u16,
        height: u16,
        cursor: usize,
        options: Options<'_>,
        lsp: crate::editor_lsp::EditorLspState,
        theme: Theme,
    ) -> Vec<String> {
        let snapshot = DocumentBuffer::new(text).snapshot();
        let mut presentation = TuiDocumentPresentation {
            cursor_byte: cursor,
            selections: options.selections,
            search_line: options.search_line.to_string(),
            search_matches: options.search_matches.clone(),
            jumplist: options.jumplist,
            history_bound_cleared: options.history_cleared,
            ..TuiDocumentPresentation::default()
        };
        seed_history(&mut presentation, options.history);
        let completion = crate::editor_completion::EditorCompletionState::default();
        let mut highlight = crate::editor_highlight::EditorHighlight::default();
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| {
                EditorWidget {
                    changed_lines: &[],
                    breakpoints: &[],
                    execution_line: None,
                    path: "src/lib.rs",
                    profile: "",
                    status: options.status,
                    status_caveat: options.status_caveat,
                    notice: options.notice,
                    find_note: options.find_note,
                    count_label: options.count_label,
                    mode: options.mode,
                    buffer_focused: options.buffer_focused,
                    pending_prefix: options.pending_prefix,
                    command_active: options.command_active,
                    command_line: options.command_line,
                    command_selection: options.command_selection,
                    search_active: options.search_active,
                    search_line: options.search_line,
                    search_count: options.search_count,
                    search_partial: options.search_partial,
                    scope: options.scope,
                    cursor_byte: presentation.cursor_byte,
                    writable: options.writable,
                    busy: options.busy,
                    snapshot: &snapshot,
                    lsp: &lsp,
                    completion: &completion,
                    highlight: &mut highlight,
                    presentation: &mut presentation,
                    theme: Arc::new(theme.clone()),
                }
                .render(frame, Rect::new(0, 0, width, height));
            })
            .unwrap();
        let buffer = terminal.backend().buffer().clone();
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect()
    }

    use codegg_protocol::lsp::{
        LspCompletionApplicabilityDto, LspCompletionCandidateDto, LspCompletionEditDto,
        LspCompletionResultDto, LspCompletionStatus,
    };

    fn completion_candidate(label: &str, applicable: bool) -> LspCompletionCandidateDto {
        LspCompletionCandidateDto {
            label: label.to_string(),
            detail: Some(format!("detail {label}")),
            kind: Some("function".to_string()),
            filter_text: None,
            sort_text: None,
            applicability: if applicable {
                LspCompletionApplicabilityDto::Applicable {
                    edit: LspCompletionEditDto {
                        start_line: 1,
                        start_character: 4,
                        end_line: 1,
                        end_character: 8,
                        new_text: label.to_string(),
                    },
                }
            } else {
                LspCompletionApplicabilityDto::NonApplicable {
                    reason: codegg_protocol::lsp::LspCompletionUnsupportedReason::Snippet,
                }
            },
        }
    }

    fn completion_state(
        candidates: Vec<LspCompletionCandidateDto>,
        status: LspCompletionStatus,
        truncated: bool,
        incomplete: bool,
    ) -> crate::editor_completion::EditorCompletionState {
        use crate::editor_completion::EditorCompletionScope;
        use crate::editor_lsp::EditorLspScope;
        let mut state = crate::editor_completion::EditorCompletionState::default();
        let scope = EditorCompletionScope {
            read_scope: EditorLspScope {
                generation: 0,
                session_id: "session".into(),
                project_id: "project".into(),
                workspace_id: "workspace".into(),
                path: "src/lib.rs".into(),
            },
            document_id: "doc".into(),
            revision: 0,
            line: 1,
            character: 8,
        };
        let request = state.begin(&scope);
        let mut result = LspCompletionResultDto::ready(
            "doc".into(),
            0,
            Some(0),
            candidates,
            truncated,
            incomplete,
        );
        result.status = status;
        assert!(state.apply(request, state.epoch(), &scope, Some(result), None));
        state
    }

    fn render_with_completion(
        text: &str,
        width: u16,
        height: u16,
        completion: &crate::editor_completion::EditorCompletionState,
    ) -> Vec<String> {
        render_with_completion_at(text, width, height, 0, completion)
    }

    fn render_with_completion_at(
        text: &str,
        width: u16,
        height: u16,
        cursor: usize,
        completion: &crate::editor_completion::EditorCompletionState,
    ) -> Vec<String> {
        let snapshot = DocumentBuffer::new(text).snapshot();
        let mut presentation = TuiDocumentPresentation {
            cursor_byte: cursor,
            ..TuiDocumentPresentation::default()
        };
        let lsp = crate::editor_lsp::EditorLspState::default();
        let options = Options {
            status: "synced",
            notice: None,
            status_caveat: false,
            find_note: "",
            count_label: "",
            mode: EditorMode::Normal,
            buffer_focused: true,
            pending_prefix: EditorPrefix::Idle,
            command_active: false,
            command_line: "",
            command_selection: 0,
            search_active: false,
            search_line: "",
            search_count: 0,
            search_partial: false,
            selections: Vec::new(),
            search_matches: Vec::new(),
            history: (0, 0),
            history_cleared: false,
            scope: codegg_protocol::document::DocumentScope::Workspace,
            writable: true,
            busy: false,
            lsp: crate::editor_lsp::EditorLspState::default(),
            jumplist: crate::document_session::Jumplist::default(),
            changed_lines: &[],
            breakpoints: &[],
            execution_line: None,
        };
        let mut highlight = crate::editor_highlight::EditorHighlight::default();
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| {
                EditorWidget {
                    changed_lines: &[],
                    breakpoints: &[],
                    execution_line: None,
                    path: "src/lib.rs",
                    profile: "",
                    status: options.status,
                    status_caveat: options.status_caveat,
                    notice: options.notice,
                    find_note: options.find_note,
                    count_label: options.count_label,
                    mode: options.mode,
                    buffer_focused: options.buffer_focused,
                    pending_prefix: options.pending_prefix,
                    command_active: options.command_active,
                    command_line: options.command_line,
                    command_selection: options.command_selection,
                    search_active: options.search_active,
                    search_line: options.search_line,
                    search_count: options.search_count,
                    search_partial: options.search_partial,
                    scope: options.scope,
                    cursor_byte: presentation.cursor_byte,
                    writable: options.writable,
                    busy: options.busy,
                    snapshot: &snapshot,
                    lsp: &lsp,
                    completion,
                    highlight: &mut highlight,
                    presentation: &mut presentation,
                    theme: Arc::new(Theme::default()),
                }
                .render(frame, Rect::new(0, 0, width, height));
            })
            .unwrap();
        let buffer = terminal.backend().buffer().clone();
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect()
    }

    #[test]
    fn completion_popup_lists_candidates_with_selection() {
        let state = completion_state(
            vec![
                completion_candidate("println!", true),
                completion_candidate("print", true),
                completion_candidate("snip", false),
            ],
            LspCompletionStatus::Ready,
            false,
            false,
        );
        let rows = render_with_completion("fn main() {}\n", 80, 24, &state).join("\n");
        assert!(rows.contains("println!"), "labels render:\n{rows}");
        assert!(rows.contains("> println!"), "first row selected:\n{rows}");
        assert!(
            rows.contains("· snippet"),
            "non-applicable names its reason:\n{rows}"
        );
        assert!(
            rows.contains("suggestions"),
            "header names the state:\n{rows}"
        );
    }

    #[test]
    fn a_non_applicable_candidate_names_its_own_reason() {
        let mut needs_edits = completion_candidate("edit", false);
        needs_edits.applicability = LspCompletionApplicabilityDto::NonApplicable {
            reason: codegg_protocol::lsp::LspCompletionUnsupportedReason::AdditionalEdits,
        };
        let state = completion_state(vec![needs_edits], LspCompletionStatus::Ready, false, false);
        let rows = render_with_completion("fn main() {}\n", 80, 24, &state).join("\n");
        assert!(
            rows.contains("· needs extra edits"),
            "the reason is the candidate's own:\n{rows}"
        );
        assert!(
            !rows.contains("· snippet"),
            "one reason does not stand in for another:\n{rows}"
        );
    }

    #[test]
    fn completion_popup_renders_below_the_cursor_with_candidates() {
        let text = "first line\ncursor line\nlast line\n";
        let cursor = text.find("cursor line").unwrap();
        let state = completion_state(
            vec![completion_candidate("cursor_candidate", true)],
            LspCompletionStatus::Ready,
            false,
            false,
        );
        let rows = render_with_completion_at(text, 80, 24, cursor, &state);
        let cursor_row = rows
            .iter()
            .position(|row| row.contains("cursor line"))
            .unwrap();
        let popup_row = rows
            .iter()
            .position(|row| row.contains("Completion"))
            .unwrap();
        assert!(rows.join("\n").contains("cursor_candidate"));
        assert!(
            popup_row > cursor_row,
            "popup is below the cursor line:\n{}",
            rows.join("\n")
        );
    }

    #[test]
    fn completion_popup_neutralizes_malicious_labels() {
        let mut evil = completion_candidate("a\x1b[31mb\nc\td", true);
        evil.detail = Some("x".repeat(500));
        let state = completion_state(vec![evil], LspCompletionStatus::Ready, false, false);
        let rows = render_with_completion("fn main() {}\n", 80, 24, &state).join("\n");
        assert!(!rows.contains('\x1b'), "no escape survives:\n{rows}");
        assert!(
            rows.contains("a [31mb c d"),
            "controls become spaces:\n{rows}"
        );
    }

    #[test]
    fn completion_popup_states_render_distinctly() {
        for (status, word) in [
            (LspCompletionStatus::NotReady, "warming"),
            (LspCompletionStatus::Stale, "re-trigger"),
            (LspCompletionStatus::Unsynced, "revision"),
            (LspCompletionStatus::Unsupported, "provider"),
        ] {
            let state = completion_state(vec![], status, false, false);
            let rows = render_with_completion("fn main() {}\n", 80, 24, &state).join("\n");
            assert!(rows.contains(word), "{status:?} must say {word}:\n{rows}");
        }
        let state = completion_state(vec![], LspCompletionStatus::Ready, false, false);
        let rows = render_with_completion("fn main() {}\n", 80, 24, &state).join("\n");
        assert!(
            !rows.contains("No suggestions"),
            "empty Ready draws no row:\n{rows}"
        );
        assert!(
            !rows.contains("Completion"),
            "empty Ready draws no popup:\n{rows}"
        );
        let mut errored = crate::editor_completion::EditorCompletionState::default();
        let scope = {
            use crate::editor_completion::EditorCompletionScope;
            use crate::editor_lsp::EditorLspScope;
            EditorCompletionScope {
                read_scope: EditorLspScope {
                    generation: 0,
                    session_id: "s".into(),
                    project_id: "p".into(),
                    workspace_id: "w".into(),
                    path: "src/lib.rs".into(),
                },
                document_id: "doc".into(),
                revision: 0,
                line: 0,
                character: 0,
            }
        };
        let request = errored.begin(&scope);
        assert!(errored.apply(
            request,
            errored.epoch(),
            &scope,
            None,
            Some("boom\n\x1b[0m".into())
        ));
        let rows = render_with_completion("fn main() {}\n", 80, 24, &errored).join("\n");
        assert!(rows.contains("boom"), "error text shows:\n{rows}");
        assert!(!rows.contains('\x1b'), "error text is sanitized:\n{rows}");
    }

    #[test]
    fn completion_popup_hides_on_terminals_too_narrow_to_fit() {
        let state = completion_state(
            vec![completion_candidate("println!", true)],
            LspCompletionStatus::Ready,
            false,
            false,
        );
        let tiny = render_with_completion("fn main() {}\n", 1, 1, &state).join("\n");
        assert!(!tiny.contains("println!"), "no room means no popup");
        let narrow = render_with_completion("fn main() {}\n", 20, 24, &state).join("\n");
        assert!(
            !narrow.contains("println!"),
            "under 24 columns means no popup"
        );
        let wide = render_with_completion("fn main() {}\n", 80, 24, &state).join("\n");
        assert!(wide.contains("println!"), "room means popup");
    }

    #[test]
    fn completion_popup_scrolls_long_lists_and_marks_budgets() {
        let candidates: Vec<_> = (0..15)
            .map(|index| completion_candidate(&format!("item-{index:02}"), true))
            .collect();
        let mut state = completion_state(candidates, LspCompletionStatus::Ready, true, true);
        for _ in 0..14 {
            state.select_next();
        }
        let rows = render_with_completion("fn main() {}\n", 80, 24, &state).join("\n");
        assert!(
            rows.contains("item-14"),
            "selected tail is visible:\n{rows}"
        );
        assert!(!rows.contains("item-00"), "the head scrolled away:\n{rows}");
        assert!(
            rows.contains("truncated"),
            "the count cap is disclosed:\n{rows}"
        );
    }

    #[test]
    fn completion_popup_on_a_huge_line_stays_bounded() {
        let text = "x".repeat(1024 * 1024);
        let state = completion_state(
            vec![completion_candidate("println!", true)],
            LspCompletionStatus::Ready,
            false,
            false,
        );
        let rows = render_with_completion(&text, 80, 24, &state).join("\n");
        assert!(rows.contains("println!"), "popup renders over huge lines");
    }

    fn styled_token(
        line: u32,
        character: u32,
        length: u32,
        kind: &str,
    ) -> codegg_protocol::lsp::LspSemanticTokenDto {
        codegg_protocol::lsp::LspSemanticTokenDto {
            line,
            character,
            length,
            token_type: kind.to_string(),
            modifiers: vec![],
        }
    }

    #[test]
    fn token_styles_come_from_theme_slots_and_stay_legible() {
        for theme in [Theme::dark(), Theme::light()] {
            let supported = [
                "keyword",
                "string",
                "number",
                "comment",
                "function",
                "method",
                "type",
                "class",
                "enum",
                "struct",
                "variable",
                "parameter",
                "property",
                "namespace",
            ];
            for kind in supported {
                let style =
                    token_style(&theme, kind).unwrap_or_else(|| panic!("{kind} must be styled"));
                let fg = style.fg.expect("styled token must set a foreground");
                assert_ne!(
                    fg, theme.background,
                    "{kind} foreground must differ from the background"
                );
            }
            assert_eq!(token_style(&theme, "vendor_custom"), None);
            assert_eq!(token_style(&theme, "totally_unknown"), None);
        }
        let dark = Theme::dark();
        assert_eq!(
            token_style(&dark, "keyword").unwrap().fg,
            Some(dark.primary)
        );
        assert_eq!(token_style(&dark, "comment").unwrap().fg, Some(dark.muted));
        assert_eq!(token_style(&dark, "string").unwrap().fg, Some(dark.success));
    }

    #[test]
    fn unknown_tokens_render_plain_while_neighbors_keep_styles() {
        use crate::editor::EditorViewport;
        let text = "let value = 42;";
        let snapshot = DocumentBuffer::new(text).snapshot();
        let theme = Arc::new(Theme::default());
        let mut presentation = TuiDocumentPresentation::default();
        let validated = crate::editor_lsp::validate_semantic_tokens(
            &snapshot,
            vec![
                styled_token(0, 0, 3, "keyword"),
                styled_token(0, 4, 5, "variable"),
                styled_token(0, 12, 2, "number"),
                styled_token(0, 4, 5, "vendor_custom_plain"),
            ],
        );
        assert_eq!(validated.accepted.len(), 3);
        let lsp = crate::editor_lsp::EditorLspState {
            semantic_tokens: validated.accepted,
            semantic_revision: Some(1),
            ..crate::editor_lsp::EditorLspState::default()
        };
        let completion = crate::editor_completion::EditorCompletionState::default();
        let mut highlight = crate::editor_highlight::EditorHighlight::default();
        let viewport = EditorViewport {
            first_line: 0,
            column: 0,
            gutter: 3,
            text_columns: 40,
            visible_lines: 5,
        };
        let mut widget = EditorWidget {
            changed_lines: &[],
            breakpoints: &[],
            execution_line: None,
            path: "src/lib.rs",
            profile: "",
            status: "synced",
            notice: None,
            status_caveat: false,
            find_note: "",
            count_label: "",
            mode: EditorMode::Normal,
            buffer_focused: true,
            pending_prefix: EditorPrefix::Idle,
            command_active: false,
            command_line: "",
            command_selection: 0,
            search_active: false,
            search_line: "",
            search_count: 0,
            search_partial: false,
            scope: codegg_protocol::document::DocumentScope::Workspace,
            cursor_byte: 0,
            writable: true,
            busy: false,
            snapshot: &snapshot,
            lsp: &lsp,
            completion: &completion,
            highlight: &mut highlight,
            presentation: &mut presentation,
            theme,
        };
        let spans = widget.line_spans(0, viewport, Style::default(), &[], 0);
        let joined: String = spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(joined.contains("let"), "{joined}");
        assert!(joined.contains("value"), "{joined}");
        assert!(joined.contains("42"), "{joined}");
        let themed = spans.iter().filter(|s| s.style.fg.is_some()).count();
        assert!(
            themed >= 2,
            "keyword and number must keep themed styles: {spans:?}"
        );
    }

    #[test]
    fn truncated_and_partial_highlights_are_disclosed_in_the_banner() {
        let truncated = crate::editor_lsp::EditorLspState {
            semantic_revision: Some(3),
            semantic_truncated: true,
            semantic_incomplete: true,
            ..crate::editor_lsp::EditorLspState::default()
        };
        let joined = render_with_lsp("content", 60, 8, 0, defaults(), truncated, Theme::default())
            .join("\n");
        assert!(
            joined.contains("truncated"),
            "truncation must be explicit: {joined}"
        );
        let partial = crate::editor_lsp::EditorLspState {
            semantic_revision: Some(3),
            semantic_incomplete: true,
            ..crate::editor_lsp::EditorLspState::default()
        };
        let joined =
            render_with_lsp("content", 60, 8, 0, defaults(), partial, Theme::default()).join("\n");
        assert!(
            joined.contains("partial"),
            "dropped spans must be explicit: {joined}"
        );
        let clean = crate::editor_lsp::EditorLspState::default();
        let joined =
            render_with_lsp("content", 60, 8, 0, defaults(), clean, Theme::default()).join("\n");
        assert!(
            !joined.contains("truncated") && !joined.contains("partial"),
            "no signal without semantic data: {joined}"
        );
    }

    #[test]
    fn semantic_highlight_preserves_current_line_and_diagnostic_markers() {
        use codegg_protocol::lsp::{LspDiagnosticDto, LspRangeDto};
        let text = "alpha\nbeta\n";
        let lsp = crate::editor_lsp::EditorLspState {
            semantic_tokens: vec![styled_token(0, 0, 5, "keyword")],
            semantic_revision: Some(1),
            diagnostics: vec![LspDiagnosticDto {
                range: LspRangeDto {
                    path: "src/lib.rs".into(),
                    workspace_relative_path: None,
                    start_line: 0,
                    start_column: 0,
                    end_line: 0,
                    end_column: 1,
                },
                severity: 1,
                tag: 0,
                code: None,
                message: "broken".into(),
                source: None,
            }],
            ..crate::editor_lsp::EditorLspState::default()
        };
        let joined = render_with_lsp(text, 40, 8, 0, defaults(), lsp, Theme::default()).join("\n");
        assert!(joined.contains("alpha"), "{joined}");
        assert!(
            joined.contains("!"),
            "{joined} diagnostic marker must survive"
        );
    }

    /// One row's spans for a viewport, with `cursor_line` passed explicitly.
    fn row_spans(
        text: &str,
        cursor_byte: usize,
        cursor_line: usize,
        column: usize,
        text_columns: u16,
        lsp: crate::editor_lsp::EditorLspState,
    ) -> Vec<Span<'static>> {
        let snapshot = DocumentBuffer::new(text).snapshot();
        let mut presentation = TuiDocumentPresentation {
            cursor_byte,
            ..TuiDocumentPresentation::default()
        };
        let completion = crate::editor_completion::EditorCompletionState::default();
        let mut highlight = crate::editor_highlight::EditorHighlight::default();
        let viewport = EditorViewport {
            first_line: 0,
            column,
            gutter: 3,
            text_columns,
            visible_lines: 4,
        };
        let mut widget = EditorWidget {
            changed_lines: &[],
            breakpoints: &[],
            execution_line: None,
            path: "src/lib.rs",
            profile: "",
            status: "synced",
            notice: None,
            status_caveat: false,
            find_note: "",
            count_label: "",
            mode: EditorMode::Normal,
            buffer_focused: true,
            pending_prefix: EditorPrefix::Idle,
            command_active: false,
            command_line: "",
            command_selection: 0,
            search_active: false,
            search_line: "",
            search_count: 0,
            search_partial: false,
            scope: codegg_protocol::document::DocumentScope::Workspace,
            cursor_byte,
            writable: true,
            busy: false,
            snapshot: &snapshot,
            lsp: &lsp,
            completion: &completion,
            highlight: &mut highlight,
            presentation: &mut presentation,
            theme: Arc::new(Theme::default()),
        };
        widget.line_spans(0, viewport, Style::default(), &[], cursor_line)
    }

    fn diagnostic(
        path: &str,
        start_line: u32,
        start_column: u32,
        end_line: u32,
        end_column: u32,
        severity: u32,
    ) -> codegg_protocol::lsp::LspDiagnosticDto {
        codegg_protocol::lsp::LspDiagnosticDto {
            range: codegg_protocol::lsp::LspRangeDto {
                path: path.to_string(),
                workspace_relative_path: None,
                start_line,
                start_column,
                end_line,
                end_column,
            },
            severity,
            tag: 0,
            code: None,
            message: "diagnostic".into(),
            source: None,
        }
    }

    fn joined(spans: &[Span<'static>]) -> String {
        spans.iter().map(|span| span.content.as_ref()).collect()
    }

    fn style_at_byte(spans: &[Span<'static>], byte: usize) -> Style {
        let mut offset = 0usize;
        for span in spans {
            let end = offset.saturating_add(span.content.len());
            if (offset..end).contains(&byte) {
                return span.style;
            }
            offset = end;
        }
        Style::default()
    }

    #[test]
    fn workspace_diagnostics_panel_renders_project_paths_and_messages() {
        let mut item = diagnostic("src/other.rs", 2, 4, 2, 8, 1);
        item.message = "workspace finding".into();
        let lsp = crate::editor_lsp::EditorLspState {
            panel: Some(crate::editor_lsp::EditorLspPanel::WorkspaceDiagnostics),
            diagnostics_status: crate::editor_lsp::DiagnosticsViewStatus::Ready,
            workspace_diagnostics: vec![crate::editor_lsp::WorkspaceEditorDiagnostic {
                path: "src/other.rs".into(),
                diagnostic: item,
            }],
            ..crate::editor_lsp::EditorLspState::default()
        };
        let rows = render_with_lsp("hello", 100, 24, 0, defaults(), lsp, Theme::default());
        let rendered = rows.join("\n");

        assert!(rendered.contains("Workspace diagnostics"), "{rendered}");
        assert!(rendered.contains("src/other.rs"), "{rendered}");
        assert!(rendered.contains("workspace finding"), "{rendered}");
    }

    #[test]
    fn a_narrow_lsp_panel_uses_the_compact_title_so_escape_stays_visible() {
        let mut item = diagnostic("src/lib.rs", 2, 4, 2, 8, 1);
        item.message = "workspace finding".into();
        let state = || crate::editor_lsp::EditorLspState {
            panel: Some(crate::editor_lsp::EditorLspPanel::Diagnostics),
            diagnostics_status: crate::editor_lsp::DiagnosticsViewStatus::Ready,
            diagnostics: vec![item.clone()],
            ..crate::editor_lsp::EditorLspState::default()
        };
        let narrow =
            render_with_lsp("hello", 46, 24, 0, defaults(), state(), Theme::default()).join("\n");
        assert!(
            narrow.contains(" Diagnostics · Enter jump · r · Esc "),
            "{narrow}"
        );
        let wide =
            render_with_lsp("hello", 120, 24, 0, defaults(), state(), Theme::default()).join("\n");
        assert!(
            wide.contains(" Diagnostics · Enter jump · r refresh · Esc close "),
            "{wide}"
        );
    }

    #[test]
    fn inline_diagnostics_use_error_precedence_and_theme_severity_colors() {
        let theme = Theme::default();
        let lsp = crate::editor_lsp::EditorLspState {
            diagnostics: vec![
                diagnostic("src/lib.rs", 0, 1, 0, 5, 2),
                diagnostic("src/lib.rs", 0, 3, 0, 4, 1),
            ],
            diagnostics_status: crate::editor_lsp::DiagnosticsViewStatus::Ready,
            ..crate::editor_lsp::EditorLspState::default()
        };
        let spans = row_spans("abcdef", 0, 0, 0, 6, lsp);
        let warning = style_at_byte(&spans, 2);
        let error = style_at_byte(&spans, 3);
        let plain = style_at_byte(&spans, 5);

        assert!(warning.add_modifier.contains(Modifier::UNDERLINED));
        assert_eq!(warning.fg, Some(theme.warning));
        assert!(error.add_modifier.contains(Modifier::UNDERLINED));
        assert_eq!(
            error.fg,
            Some(theme.error),
            "error wins over overlapping warning"
        );
        assert!(!plain.add_modifier.contains(Modifier::UNDERLINED));
    }

    #[test]
    fn inline_diagnostics_clip_to_visible_bytes_and_refuse_malformed_utf16() {
        let clipped = diagnostic_ranges_for_line(
            "src/lib.rs",
            0,
            "a😀bcd",
            "a😀bcd".len(),
            5..7,
            &[diagnostic("src/lib.rs", 0, 1, 0, 6, 2)],
        );
        assert_eq!(clipped, vec![(5..7, 2)]);

        // A diagnostic past a bounded row prefix clips to the bytes read.
        let partial = diagnostic_ranges_for_line(
            "src/lib.rs",
            0,
            "a😀b",
            "a😀bcdef".len(),
            5..6,
            &[diagnostic("src/lib.rs", 0, 1, 0, 100, 2)],
        );
        assert_eq!(partial, vec![(5..6, 2)]);

        let malformed = diagnostic_ranges_for_line(
            "src/lib.rs",
            0,
            "a😀b",
            "a😀b".len(),
            1..6,
            &[diagnostic("src/lib.rs", 0, 2, 0, 3, 1)],
        );
        assert!(malformed.is_empty());

        let wrong_path = diagnostic_ranges_for_line(
            "src/lib.rs",
            0,
            "abcdef",
            6,
            0..6,
            &[diagnostic("src/other.rs", 0, 0, 0, 6, 1)],
        );
        assert!(wrong_path.is_empty());
    }

    #[test]
    fn an_over_budget_line_refuses_inline_diagnostic_spans() {
        let text = "x".repeat(crate::editor::MAX_RENDER_LINE_BYTES + 1);
        let lsp = crate::editor_lsp::EditorLspState {
            diagnostics: vec![diagnostic("src/lib.rs", 0, 0, 0, 4, 1)],
            diagnostics_status: crate::editor_lsp::DiagnosticsViewStatus::Ready,
            ..crate::editor_lsp::EditorLspState::default()
        };
        let spans = row_spans(&text, 0, 0, 0, 20, lsp);

        assert!(joined(&spans).contains("too long"));
        assert!(!spans
            .iter()
            .any(|span| span.style.add_modifier.contains(Modifier::UNDERLINED)));
    }

    /// A row far past the window reads and walks only the window.
    #[test]
    fn a_row_reads_and_walks_only_as_far_as_its_window() {
        let text = format!("{}\n", "abcdefghij".repeat(400));
        let before = crate::render_cost::snapshot();
        let spans = row_spans(&text, 0, 0, 0, 40, Default::default());
        let cost = crate::render_cost::snapshot().since(&before);

        assert_eq!(
            joined(&spans),
            "abcdefghij".repeat(4),
            "the row draws the 40 columns it was given"
        );
        assert!(
            cost.editor_row_bytes <= 42 * 4,
            "a {}-byte row must be read as far as its 40 columns: {} bytes",
            text.len(),
            cost.editor_row_bytes
        );
        assert_eq!(cost.editor_row_reads, 1, "one row, one read");
    }

    /// Multi-byte characters are read at a character boundary, not split.
    #[test]
    fn a_multi_byte_row_draws_its_whole_window() {
        let text = format!("{}\n", "漢字テキスト".repeat(30));
        let spans = row_spans(&text, 0, 0, 0, 120, Default::default());
        assert_eq!(
            joined(&spans),
            "漢字テキスト".repeat(10),
            "a row of three-byte characters must draw its 120 columns"
        );
        assert_eq!(
            spans.iter().map(|span| span.width()).sum::<usize>(),
            120,
            "the drawn window is exactly the columns it was given"
        );
    }

    /// A wide character straddling the window end is kept whole.
    #[test]
    fn the_clip_keeps_a_character_that_straddles_its_end() {
        let text = "漢漢漢漢漢\n";
        let spans = row_spans(text, 0, 0, 0, 5, Default::default());
        assert_eq!(
            joined(&spans),
            "漢漢漢",
            "the character that begins before the window's end is drawn whole"
        );
    }

    /// A character that straddles the **scroll column** is kept whole.
    #[test]
    fn the_clip_keeps_a_character_that_straddles_its_start() {
        let text = "漢漢漢漢漢\n";
        let spans = row_spans(text, 0, 0, 3, 4, Default::default());
        assert_eq!(
            joined(&spans),
            "漢漢漢",
            "the character that ends past the scroll column starts the window"
        );
    }

    /// Scrolled-past-end rows draw one empty span; an empty line draws only the cursor cell.
    #[test]
    fn the_unstarted_rows_draw_what_they_always_drew() {
        let scrolled = row_spans("abc\n", 0, 0, 9, 10, Default::default());
        assert_eq!(scrolled.len(), 1, "a scrolled-past row draws one cell");
        assert_eq!(joined(&scrolled), "", "and it is empty");

        let empty = row_spans("\n", 0, 0, 0, 10, Default::default());
        assert_eq!(empty.len(), 1, "the cursor's own cell on an empty line");
        assert_eq!(joined(&empty), " ", "drawn as one space, not nothing");
    }

    /// The row's cursor cell uses the frame's resolved cursor line.
    #[test]
    fn the_cursor_cell_uses_the_row_the_frame_resolved() {
        let snapshot = DocumentBuffer::new("abc\ndef\n").snapshot();
        let mut presentation = TuiDocumentPresentation::default();
        let lsp = crate::editor_lsp::EditorLspState::default();
        let completion = crate::editor_completion::EditorCompletionState::default();
        let mut highlight = crate::editor_highlight::EditorHighlight::default();
        let widget = EditorWidget {
            changed_lines: &[],
            breakpoints: &[],
            execution_line: None,
            path: "src/lib.rs",
            profile: "",
            status: "synced",
            notice: None,
            status_caveat: false,
            find_note: "",
            count_label: "",
            mode: EditorMode::Normal,
            buffer_focused: true,
            pending_prefix: EditorPrefix::Idle,
            command_active: false,
            command_line: "",
            command_selection: 0,
            search_active: false,
            search_line: "",
            search_count: 0,
            search_partial: false,
            scope: codegg_protocol::document::DocumentScope::Workspace,
            cursor_byte: 1,
            writable: true,
            busy: false,
            snapshot: &snapshot,
            lsp: &lsp,
            completion: &completion,
            highlight: &mut highlight,
            presentation: &mut presentation,
            theme: Arc::new(Theme::default()),
        };
        assert_eq!(
            widget.cursor_cell(0, "abc", 3, 0, 0, 3, 0),
            Some((1, 2)),
            "on the row the frame resolved, the cursor owns its cell"
        );
        assert_eq!(
            widget.cursor_cell(4, "def", 3, 1, 4, 7, 0),
            None,
            "a row the frame did not resolve the cursor to has no cursor cell"
        );
        assert_eq!(
            widget
                .head_cells(4, "def", 3, 1, 4, 7, 0)
                .iter()
                .filter(|(_, _, primary)| *primary)
                .count(),
            0,
            "the cursor's head is not folded into a row it is not on"
        );
    }

    /// A server token outranks the scan where it covers; the scan keeps the rest.
    #[test]
    fn the_style_sweep_keeps_the_scan_beside_a_partial_token() {
        let theme = Theme::default();
        let text = "let value = \"abcdef\";\n";
        let snapshot = DocumentBuffer::new(text).snapshot();
        let validated = crate::editor_lsp::validate_semantic_tokens(
            &snapshot,
            vec![styled_token(0, 15, 3, "keyword")],
        );
        assert_eq!(
            validated.accepted.len(),
            1,
            "the fixture's token must survive validation"
        );
        let lsp = crate::editor_lsp::EditorLspState {
            semantic_tokens: validated.accepted,
            semantic_revision: Some(1),
            ..crate::editor_lsp::EditorLspState::default()
        };
        let plain = row_spans(text, 0, 0, 0, 40, Default::default());
        let spans = row_spans(text, 0, 0, 0, 40, lsp);

        let colours = |spans: &[Span<'static>]| -> Vec<Option<ratatui::style::Color>> {
            spans
                .iter()
                .flat_map(|span| {
                    span.content
                        .chars()
                        .map(|_| span.style.fg)
                        .collect::<Vec<_>>()
                })
                .collect()
        };
        let plain = colours(&plain);
        let tinted = colours(&spans);
        let content = text.trim_end_matches('\n').len();
        assert_eq!(plain.len(), content, "the fixture row is plain ASCII");
        assert_eq!(tinted.len(), plain.len(), "the token changed no characters");
        for byte in 0..content {
            if (15..18).contains(&byte) {
                assert_eq!(
                    tinted[byte],
                    Some(theme.primary),
                    "the token's own bytes take the token's colour: {spans:?}"
                );
            } else {
                assert_eq!(
                    tinted[byte], plain[byte],
                    "byte {byte} keeps the scan's colour where the token does not cover: {spans:?}"
                );
            }
        }
        assert_ne!(
            plain[16],
            Some(theme.primary),
            "the fixture's token must be distinguishable from the scan"
        );
    }

    /// A token running past the window still colours the visible part.
    #[test]
    fn a_token_running_past_the_window_colours_what_is_on_screen() {
        let theme = Theme::default();
        let text = format!("{}\n", "x".repeat(3_000));
        let snapshot = DocumentBuffer::new(&text).snapshot();
        let validated = crate::editor_lsp::validate_semantic_tokens(
            &snapshot,
            vec![styled_token(0, 0, 500, "keyword")],
        );
        assert_eq!(
            validated.accepted.len(),
            1,
            "the fixture's token must survive validation"
        );
        let lsp = crate::editor_lsp::EditorLspState {
            semantic_tokens: validated.accepted,
            semantic_revision: Some(1),
            ..crate::editor_lsp::EditorLspState::default()
        };
        let spans = row_spans(&text, 0, 0, 0, 40, lsp);

        assert_eq!(joined(&spans), "x".repeat(40), "the row draws its window");
        assert!(
            spans
                .iter()
                .all(|span| span.style.fg == Some(theme.primary)),
            "every drawn byte is inside the token, so every drawn byte is the \
             token's colour: {spans:?}"
        );
    }

    #[test]
    fn semantic_tokens_do_not_break_horizontal_clipping() {
        let text = format!("{} // {}", "x".repeat(5000), "tail");
        let snapshot = DocumentBuffer::new(&text).snapshot();
        let validated = crate::editor_lsp::validate_semantic_tokens(
            &snapshot,
            vec![styled_token(0, 0, 3, "keyword")],
        );
        let lsp = crate::editor_lsp::EditorLspState {
            semantic_tokens: validated.accepted,
            semantic_revision: Some(1),
            ..crate::editor_lsp::EditorLspState::default()
        };
        let lines = render_with_lsp(&text, 30, 8, 0, defaults(), lsp, Theme::default());
        let widest = lines
            .iter()
            .map(|line| line.trim_end().chars().count())
            .max()
            .unwrap_or(0);
        assert!(
            widest <= 30,
            "semantic spans must stay viewport-bounded: {widest}"
        );
    }

    #[test]
    fn normal_mode_draws_a_reverse_video_cursor() {
        let theme = Theme::default();
        let height = 8;
        let buffer = render_buffer(
            "alpha\nbeta\ngamma",
            30,
            height,
            6,
            Options {
                mode: EditorMode::Normal,
                buffer_focused: false,
                ..defaults()
            },
        );
        let reversed = body_cells(&buffer, height)
            .into_iter()
            .filter(|cell| cell.fg == theme.background && cell.bg == theme.foreground)
            .collect::<Vec<_>>();
        assert_eq!(
            reversed.len(),
            1,
            "exactly one cell may be reverse-video, and it is the cursor"
        );
        let cursor_symbol = &buffer[(TEXT_X, 1 + 1)];
        assert_eq!(cursor_symbol.symbol(), "b");
    }

    #[test]
    fn insert_mode_draws_a_bar_and_never_a_block() {
        let theme = Theme::default();
        let height = 8;
        let buffer = render_buffer(
            "alpha\nbeta",
            30,
            height,
            6,
            Options {
                mode: EditorMode::Insert,
                buffer_focused: true,
                ..defaults()
            },
        );
        let bars = body_cells(&buffer, height)
            .into_iter()
            .filter(|cell| cell.modifier.contains(Modifier::UNDERLINED))
            .collect::<Vec<_>>();
        assert_eq!(bars.len(), 1, "exactly one Insert caret must be drawn");
        assert_eq!(
            bars[0].bg, theme.alternate_bg,
            "a block in Insert would hide the character being typed over"
        );
        assert_ne!(
            bars[0].bg, theme.foreground,
            "the Insert caret must not reverse the cell it sits on"
        );
    }

    #[test]
    fn a_cursor_at_the_end_of_a_line_is_still_visible() {
        let theme = Theme::default();
        let buffer = render_buffer(
            "alpha\nbeta",
            30,
            8,
            5,
            Options {
                buffer_focused: false,
                ..defaults()
            },
        );
        let cell = &buffer[(4 + 5, 1)];
        assert_eq!(cell.symbol(), " ");
        assert_eq!(cell.fg, theme.background);
        assert_eq!(cell.bg, theme.foreground);
    }

    #[test]
    fn the_cursor_line_is_readable_on_a_dark_theme() {
        let theme = Theme::default();
        let buffer = render_buffer("alpha\nbeta", 30, 8, 0, defaults());
        let style = body_style(&buffer, 0, 1);
        let fg = style.fg;
        let bg = if style.bg == ratatui::style::Color::Reset {
            theme.background
        } else {
            style.bg
        };
        assert_ne!(
            fg, theme.alternate_bg,
            "the cursor line must not paint a background color as its foreground"
        );
        assert!(
            (luminance(fg) - luminance(bg)).abs() > 0.5,
            "cursor-line text {fg:?} on {bg:?} has too little contrast to read"
        );
    }

    #[test]
    fn the_document_area_carries_the_theme_background() {
        let theme = Theme::default();
        let buffer = render_buffer("alpha", 30, 8, 0, defaults());
        let trailing = &buffer[(14, 1)];
        assert_eq!(
            trailing.bg, theme.background,
            "the document area must not fall back to the terminal default"
        );
    }

    #[test]
    fn selected_text_stays_readable_against_the_selection_background() {
        let theme = Theme::default();
        let snapshot = DocumentBuffer::new("alpha\nbeta").snapshot();
        let buffer = render_buffer(
            "alpha\nbeta",
            30,
            8,
            4,
            Options {
                buffer_focused: true,
                selections: vec![selection_over(&snapshot, 1..4)],
                ..defaults()
            },
        );
        let cell = body_style(&buffer, 0, 1);
        assert_eq!(cell.bg, theme.selection, "selection must paint bg");
        let fg = cell.fg;
        assert_eq!(fg, theme.foreground);
        assert!(
            (luminance(fg) - luminance(theme.selection)).abs() > 0.3,
            "selected text {fg:?} on {:?} is not readable",
            theme.selection
        );
        assert_ne!(body_style(&buffer, 1, 1).bg, theme.selection);
    }

    #[test]
    fn a_search_match_is_highlighted_and_still_readable() {
        let theme = Theme::default();
        let buffer = render_buffer(
            "aaa bbb aaa",
            30,
            8,
            0,
            Options {
                buffer_focused: false,
                search_line: "aaa",
                search_count: 2,
                search_matches: vec![0..3, 8..11],
                ..defaults()
            },
        );
        let cell = body_style(&buffer, 0, 1);
        assert_eq!(
            cell.bg, theme.selection_dim,
            "a `/` match must be highlighted in the text"
        );
        let fg = cell.fg;
        assert_eq!(fg, theme.foreground);
        assert!((luminance(fg) - luminance(theme.selection_dim)).abs() > 0.3);
        assert_ne!(body_style(&buffer, 0, 4).bg, theme.selection_dim);
    }

    #[test]
    fn the_cursor_is_painted_over_a_search_match_and_a_selection() {
        let theme = Theme::default();
        let snapshot = DocumentBuffer::new("aaa bbb").snapshot();
        // One match (`vec![0..3]`) is a set of ranges, not a range-to-vec mistake;
        // the lint cannot tell, so this justifies `single_range_in_vec_init`.
        #[allow(clippy::single_range_in_vec_init)]
        let matches = vec![0..3];
        let buffer = render_buffer(
            "aaa bbb",
            30,
            8,
            0,
            Options {
                buffer_focused: false,
                selections: vec![selection_over(&snapshot, 0..3)],
                search_line: "aaa",
                search_count: 1,
                search_matches: matches,
                ..defaults()
            },
        );
        let cursor_cell = body_style(&buffer, 0, 0);
        assert_eq!(cursor_cell.bg, theme.foreground);
        assert_eq!(cursor_cell.fg, theme.background);
    }

    #[test]
    fn the_search_line_appears_in_the_banner_while_it_is_open() {
        let height = 8;
        let lines = render(
            "alpha",
            40,
            height,
            0,
            Options {
                search_active: true,
                search_line: "host_status",
                ..defaults()
            },
        );
        let banner = &lines[banner_row(height) as usize];
        assert!(
            banner.contains("/host_status_"),
            "the open `/` line belongs on the banner row: {banner:?}"
        );
    }

    #[test]
    fn a_partial_search_says_so_rather_than_reading_as_complete() {
        let height = 8;
        let lines = render(
            "alpha",
            40,
            height,
            0,
            Options {
                search_line: "alph",
                search_count: 3,
                search_partial: true,
                ..defaults()
            },
        );
        let readout = &lines[readout_row(height) as usize];
        assert!(readout.contains("3 matches"), "{readout:?}");
        assert!(readout.contains("partial"), "{readout:?}");
        let plain = render(
            "alpha",
            40,
            height,
            0,
            Options {
                search_line: "alph",
                search_count: 3,
                search_partial: false,
                ..defaults()
            },
        );
        let plain_readout = &plain[readout_row(height) as usize];
        assert!(plain_readout.contains("3 matches"), "{plain_readout:?}");
        assert!(!plain_readout.contains("partial"), "{plain_readout:?}");
    }

    /// The picker lists visited positions newest first with the bound count in its title.
    #[test]
    fn the_jumplist_picker_lists_positions_newest_first() {
        use crate::document_session::{Jumplist, JumplistEntry, JumplistIdentity};
        let mut jumplist = Jumplist::default();
        for byte in [0, 11] {
            jumplist.push(JumplistEntry {
                identity: JumplistIdentity::default(),
                byte,
            });
        }
        jumplist.open_picker();
        let painted = render(
            "alpha\nbeta\ngamma\n",
            60,
            12,
            11,
            Options {
                jumplist,
                ..defaults()
            },
        )
        .join("\n");

        assert!(
            painted.contains("jumplist · 2/32"),
            "the title carries the count against the named bound, got:\n{painted}"
        );
        let newest = painted
            .find("    3  gamma")
            .expect("the newest entry's row");
        let oldest = painted
            .find("    1  alpha")
            .expect("the oldest entry's row");
        assert!(
            newest < oldest,
            "newest first, so the most recent jump is the first row, got:\n{painted}"
        );
        assert!(
            !painted.contains("oldest dropped"),
            "below the bound nothing is dropped, so nothing claims it is:\n{painted}"
        );
    }

    /// At the bound the picker title discloses oldest-entry pruning.
    #[test]
    fn the_jumplist_picker_discloses_the_bound_it_holds_at() {
        use crate::document_session::{
            Jumplist, JumplistEntry, JumplistIdentity, MAX_JUMPLIST_ENTRIES,
        };
        let mut jumplist = Jumplist::default();
        for byte in 0..MAX_JUMPLIST_ENTRIES {
            jumplist.push(JumplistEntry {
                identity: JumplistIdentity::default(),
                byte,
            });
        }
        jumplist.open_picker();
        let painted = render(
            "alpha\nbeta\ngamma\n",
            60,
            12,
            0,
            Options {
                jumplist,
                ..defaults()
            },
        )
        .join("\n");

        assert!(
            painted.contains(&format!(
                "jumplist · {MAX_JUMPLIST_ENTRIES}/{MAX_JUMPLIST_ENTRIES}"
            )),
            "the count reaches the bound, got:\n{painted}"
        );
        assert!(
            painted.contains("oldest dropped at the bound"),
            "at the bound the picker says what a further push costs, got:\n{painted}"
        );
    }

    /// A time cursor nobody can see is a rename.
    #[test]
    fn the_history_position_is_disclosed_only_when_the_cursor_is_not_at_the_tip() {
        let height = 8;
        let at_tip = render(
            "alpha",
            40,
            height,
            0,
            Options {
                history: (3, 3),
                ..defaults()
            },
        );
        let banner = &at_tip[banner_row(height) as usize];
        assert!(
            !banner.contains("history"),
            "at the tip there is nothing to disclose: {banner:?}"
        );

        let behind = render(
            "alpha",
            40,
            height,
            0,
            Options {
                history: (1, 3),
                ..defaults()
            },
        );
        let banner = &behind[banner_row(height) as usize];
        assert!(
            banner.contains("history 1/3"),
            "the position belongs on the banner row: {banner:?}"
        );
    }

    /// A clear at the bound explains itself instead of leaving `u` broken.
    #[test]
    fn the_banner_names_a_history_cleared_at_its_bound() {
        let height = 8;
        let cleared = render(
            "alpha",
            100,
            height,
            0,
            Options {
                history_cleared: true,
                ..defaults()
            },
        );
        let banner = &cleared[banner_row(height) as usize];
        assert!(
            banner.contains("history cleared at its bound"),
            "the fallback is disclosed rather than silent: {banner:?}"
        );
    }

    /// The rename preview renders the files it would change and says nothing is applied.
    #[test]
    fn the_rename_preview_names_the_files_it_would_change() {
        use codegg_protocol::lsp::{
            LspReadOperation, LspReadPayloadDto, LspReadResultDto, LspReadStatus, LspRenameFileDto,
            LspRenamePreviewDto,
        };
        let mut options = defaults();
        options.lsp.panel = Some(crate::editor_lsp::EditorLspPanel::ReadResult);
        options.lsp.read_result = Some(LspReadResultDto {
            operation: LspReadOperation::RenamePreview,
            status: LspReadStatus::Ready,
            payload: Some(LspReadPayloadDto::RenamePreview(LspRenamePreviewDto {
                old_name: Some("old".to_string()),
                new_name: "renamed".to_string(),
                edit_count: 2,
                files: vec![LspRenameFileDto {
                    path: "src/lib.rs".to_string(),
                    edit_count: 2,
                }],
                warnings: Vec::new(),
                truncated: false,
                base_stale: false,
                candidate: None,
            })),
        });

        let painted = render("hello", 72, 20, 0, options).join("\n");
        assert!(
            painted.contains("renamed"),
            "the preview names the new name, got:\n{painted}"
        );
        assert!(
            painted.contains("src/lib.rs"),
            "and the file it would change, got:\n{painted}"
        );
        assert!(
            painted.contains("not applied"),
            "and says that nothing is applied, got:\n{painted}"
        );
    }

    #[test]
    fn the_format_preview_shows_the_diff_and_says_it_is_not_applied() {
        use codegg_protocol::lsp::{
            LspFormatPreviewDto, LspReadOperation, LspReadPayloadDto, LspReadResultDto,
            LspReadStatus,
        };
        let mut options = defaults();
        options.lsp.panel = Some(crate::editor_lsp::EditorLspPanel::ReadResult);
        options.lsp.read_result = Some(LspReadResultDto {
            operation: LspReadOperation::FormatPreview,
            status: LspReadStatus::Ready,
            payload: Some(LspReadPayloadDto::FormatPreview(LspFormatPreviewDto {
                path: "src/lib.rs".to_string(),
                edit_count: 1,
                before_hash: "a".to_string(),
                after_hash: "b".to_string(),
                diff: "- let x = 1;\n+ let x =  1;".to_string(),
                truncated: false,
                base_stale: false,
                candidate: None,
            })),
        });

        let painted = render("hello", 72, 20, 0, options).join("\n");
        assert!(
            painted.contains("let x =  1;"),
            "the preview shows the diff, got:\n{painted}"
        );
        assert!(
            painted.contains("not applied"),
            "and says that nothing is applied, got:\n{painted}"
        );
    }

    /// The code-action panel lists every offered action and says which can be applied.
    #[test]
    fn the_code_action_panel_lists_the_offer_and_says_which_can_be_applied() {
        use codegg_protocol::lsp::{
            LspCodeActionDto, LspCodeActionUnavailable, LspPreviewCandidateDto, LspPreviewPatchDto,
            LspReadOperation, LspReadPayloadDto, LspReadResultDto, LspReadStatus,
        };
        let mut options = defaults();
        options.lsp.panel = Some(crate::editor_lsp::EditorLspPanel::ReadResult);
        options.lsp.read_result = Some(LspReadResultDto {
            operation: LspReadOperation::CodeActionPreview,
            status: LspReadStatus::Ready,
            payload: Some(LspReadPayloadDto::CodeActions {
                actions: vec![
                    LspCodeActionDto {
                        title: "Add the missing import".to_string(),
                        kind: Some("quickfix".to_string()),
                        preferred: true,
                        disabled_reason: None,
                        has_edit: true,
                        has_command: false,
                        candidate: Some(LspPreviewCandidateDto {
                            preview_id: "editor-preview-1".to_string(),
                            preview_revision: 1,
                            preview_digest: "a".repeat(64),
                            kind: "code_action".to_string(),
                            title: "Add the missing import".to_string(),
                            provenance: "editor:code_action:Add the missing import".to_string(),
                            patches: vec![LspPreviewPatchDto {
                                path: "src/lib.rs".to_string(),
                                patch: "@@ -1 +1 @@\n-a\n+b\n".to_string(),
                                original_hash: "b".repeat(64),
                            }],
                        }),
                        unavailable: None,
                    },
                    LspCodeActionDto {
                        title: "Run the test suite".to_string(),
                        kind: None,
                        preferred: false,
                        disabled_reason: None,
                        has_edit: false,
                        has_command: true,
                        candidate: None,
                        unavailable: Some(LspCodeActionUnavailable::Command),
                    },
                ],
                truncated: false,
            }),
        });

        let painted = render("hello", 96, 24, 0, options).join("\n");
        assert!(
            painted.contains("Add the missing import"),
            "the panel names the action, got:\n{painted}"
        );
        assert!(
            painted.contains("ready to apply"),
            "and says the applicable one can be applied, got:\n{painted}"
        );
        assert!(
            painted.contains("Run the test suite"),
            "the unapplicable action is listed too, got:\n{painted}"
        );
        assert!(
            painted.contains("command"),
            "and says why it cannot be applied, got:\n{painted}"
        );
    }

    /// The code-action panel keeps the selected action visible when the offer exceeds its height.
    #[test]
    fn the_code_action_panel_keeps_the_selected_action_visible() {
        use codegg_protocol::lsp::{
            LspCodeActionDto, LspPreviewCandidateDto, LspPreviewPatchDto, LspReadOperation,
            LspReadPayloadDto, LspReadResultDto, LspReadStatus,
        };
        let action = |index: usize| LspCodeActionDto {
            title: format!("Action {index}"),
            kind: Some("quickfix".to_string()),
            preferred: false,
            disabled_reason: None,
            has_edit: true,
            has_command: false,
            candidate: Some(LspPreviewCandidateDto {
                preview_id: format!("editor-preview-{index}"),
                preview_revision: 1,
                preview_digest: "a".repeat(64),
                kind: "code_action".to_string(),
                title: format!("Action {index}"),
                provenance: format!("editor:code_action:Action {index}"),
                patches: vec![LspPreviewPatchDto {
                    path: "src/lib.rs".to_string(),
                    patch: "@@ -1 +1 @@\n-a\n+b\n".to_string(),
                    original_hash: "b".repeat(64),
                }],
            }),
            unavailable: None,
        };

        let mut options = defaults();
        options.lsp.panel = Some(crate::editor_lsp::EditorLspPanel::ReadResult);
        options.lsp.selected_index = 10;
        options.lsp.read_result = Some(LspReadResultDto {
            operation: LspReadOperation::CodeActionPreview,
            status: LspReadStatus::Ready,
            payload: Some(LspReadPayloadDto::CodeActions {
                actions: (0..12).map(action).collect(),
                truncated: false,
            }),
        });

        let painted = render("hello", 96, 24, 0, options).join("\n");
        assert!(
            painted.contains("> Action 10"),
            "the selected action must be visible and marked, got:\n{painted}"
        );
        assert!(
            !painted.contains("Action 0\n"),
            "the window must have moved past the earlier actions, got:\n{painted}"
        );
    }

    /// A preview that became a candidate is not "not applied" any more.
    #[test]
    fn a_preview_with_a_candidate_says_it_is_ready_to_apply() {
        use codegg_protocol::lsp::{
            LspFormatPreviewDto, LspPreviewCandidateDto, LspPreviewPatchDto, LspReadOperation,
            LspReadPayloadDto, LspReadResultDto, LspReadStatus,
        };
        let mut options = defaults();
        options.lsp.panel = Some(crate::editor_lsp::EditorLspPanel::ReadResult);
        options.lsp.read_result = Some(LspReadResultDto {
            operation: LspReadOperation::FormatPreview,
            status: LspReadStatus::Ready,
            payload: Some(LspReadPayloadDto::FormatPreview(LspFormatPreviewDto {
                path: "src/lib.rs".to_string(),
                edit_count: 1,
                before_hash: "a".to_string(),
                after_hash: "b".to_string(),
                diff: "- let x = 1;\n+ let x =  1;".to_string(),
                truncated: false,
                base_stale: false,
                candidate: Some(LspPreviewCandidateDto {
                    preview_id: "editor-preview-1".to_string(),
                    preview_revision: 1,
                    preview_digest: "a".repeat(64),
                    kind: "formatting".to_string(),
                    title: "Format src/lib.rs".to_string(),
                    provenance: "editor:format:src/lib.rs".to_string(),
                    patches: vec![LspPreviewPatchDto {
                        path: "src/lib.rs".to_string(),
                        patch: "@@ -1 +1 @@\n- let x = 1;\n+ let x =  1;".to_string(),
                        original_hash: "b".repeat(64),
                    }],
                }),
            })),
        });

        let painted = render("hello", 72, 20, 0, options).join("\n");
        assert!(
            painted.contains("ready to apply"),
            "a candidate is ready to apply, got:\n{painted}"
        );
        assert!(
            !painted.contains("not applied"),
            "and must not still claim that nothing is applied, got:\n{painted}"
        );
    }

    #[test]
    fn a_truncated_preview_says_it_cannot_be_applied() {
        use codegg_protocol::lsp::{
            LspFormatPreviewDto, LspReadOperation, LspReadPayloadDto, LspReadResultDto,
            LspReadStatus,
        };
        let mut options = defaults();
        options.lsp.panel = Some(crate::editor_lsp::EditorLspPanel::ReadResult);
        options.lsp.read_result = Some(LspReadResultDto {
            operation: LspReadOperation::FormatPreview,
            status: LspReadStatus::Ready,
            payload: Some(LspReadPayloadDto::FormatPreview(LspFormatPreviewDto {
                path: "src/lib.rs".to_string(),
                edit_count: 1,
                before_hash: "a".to_string(),
                after_hash: "b".to_string(),
                diff: "- let x = 1;\n+ let x =  1;".to_string(),
                truncated: true,
                base_stale: false,
                candidate: None,
            })),
        });

        let painted = render("hello", 72, 20, 0, options).join("\n");
        assert!(
            painted.contains("truncated"),
            "a truncated preview must say it is truncated, got:\n{painted}"
        );
        assert!(
            !painted.contains("ready to apply"),
            "and must not offer itself as applicable, got:\n{painted}"
        );
    }

    #[test]
    fn changed_line_numbers_use_the_changed_token_without_touching_text_or_clean_rows() {
        use codegg_protocol::git::GitLineRangeDto;
        let text = "alpha\nbeta\ngamma\ndelta";
        let theme = Theme::default();
        let clean = render_buffer(text, 36, 10, 0, defaults());
        let changed_lines = [GitLineRangeDto { start: 2, end: 3 }];
        let highlighted = render_buffer(
            text,
            36,
            10,
            0,
            Options {
                changed_lines: &changed_lines,
                ..defaults()
            },
        );
        let clean_rows = lines_of(&clean);
        let highlighted_rows = lines_of(&highlighted);
        assert_eq!(
            highlighted_rows, clean_rows,
            "highlighting changes no glyph, marker or column"
        );
        let mut highlighted_rows_seen = 0usize;
        let mut changed_cells = 0usize;
        for y in 0..highlighted.area.height {
            let row = &highlighted_rows[y as usize];
            let line = if row.contains("beta") {
                Some(2usize)
            } else if row.contains("gamma") {
                Some(3usize)
            } else if row.contains("alpha") {
                Some(1usize)
            } else if row.contains("delta") {
                Some(4usize)
            } else {
                None
            };
            let mut row_has_changed_digit = false;
            for x in 0..highlighted.area.width {
                let before = &clean[(x, y)];
                let after = &highlighted[(x, y)];
                let symbol = after.symbol();
                let differs = before.symbol() != symbol
                    || before.fg != after.fg
                    || before.bg != after.bg
                    || before.modifier != after.modifier;
                if differs {
                    assert!(
                        symbol.chars().all(|ch| ch.is_ascii_digit() || ch == ' '),
                        "only gutter number cells may change, got {symbol:?} at ({x}, {y}) in {row:?}"
                    );
                    assert!(
                        matches!(line, Some(2 | 3)),
                        "only changed line rows may be styled, got {row:?}"
                    );
                    assert_eq!(
                        after.fg, theme.changed,
                        "changed line numbers use the changed token"
                    );
                    assert_eq!(after.bg, before.bg, "the changed line keeps its background");
                    assert_eq!(
                        after.modifier, before.modifier,
                        "the changed line keeps its weight"
                    );
                    changed_cells += 1;
                    if symbol.chars().any(|ch| ch.is_ascii_digit()) {
                        row_has_changed_digit = true;
                    }
                }
            }
            if matches!(line, Some(1 | 4)) {
                assert!(
                    !row_has_changed_digit,
                    "a clean line row keeps its gutter style: {row:?}"
                );
            }
            if matches!(line, Some(2 | 3)) {
                assert!(
                    row_has_changed_digit,
                    "a changed row highlights its line number: {row:?}"
                );
                highlighted_rows_seen += 1;
            }
        }
        assert_eq!(highlighted_rows_seen, 2, "both changed rows are visible");
        assert!(changed_cells > 0, "changed gutter cells carry the token");

        let empty = render_buffer(
            text,
            36,
            10,
            0,
            Options {
                changed_lines: &[],
                ..defaults()
            },
        );
        let plain = render_buffer(text, 36, 10, 0, defaults());
        for y in 0..empty.area.height {
            for x in 0..empty.area.width {
                let a = &empty[(x, y)];
                let b = &plain[(x, y)];
                assert_eq!(
                    (a.symbol(), a.fg, a.bg, a.modifier),
                    (b.symbol(), b.fg, b.bg, b.modifier),
                    "an empty projection is byte-identical at ({x}, {y})"
                );
            }
        }

        let first = render_buffer(
            text,
            36,
            10,
            0,
            Options {
                changed_lines: &[GitLineRangeDto { start: 1, end: 1 }],
                ..defaults()
            },
        );
        let first_rows = lines_of(&first);
        let y = first_rows
            .iter()
            .position(|row| row.contains("alpha"))
            .expect("the first line row") as u16;
        let x = (0..first.area.width)
            .find(|x| first[(*x, y)].symbol() == "1")
            .expect("the first line number cell");
        assert_eq!(
            first[(x, y)].fg,
            theme.changed,
            "the current line number is also highlighted when changed"
        );
        assert_eq!(
            first[(x, y)].bg,
            clean[(x, y)].bg,
            "the gutter background stays"
        );
        assert_eq!(
            first[(x, y)].modifier,
            clean[(x, y)].modifier,
            "the current-line gutter weight stays"
        );
    }

    #[test]
    fn gutter_marks_breakpoints_and_the_stopped_execution_line() {
        let text = "alpha
beta
gamma
delta";
        let theme = Theme::default();
        let breakpoints = [2u32];
        let buffer = render_buffer(
            text,
            36,
            10,
            0,
            Options {
                breakpoints: &breakpoints,
                execution_line: Some(3),
                ..defaults()
            },
        );
        let rows = lines_of(&buffer);
        let row_y = |needle: &str| {
            rows.iter()
                .position(|row| row.contains(needle))
                .unwrap_or_else(|| panic!("missing row {needle:?}: {rows:?}")) as u16
        };
        let cell_for = |y: u16, symbol: &str| {
            (0..buffer.area.width)
                .find(|x| buffer[(*x, y)].symbol() == symbol)
                .map(|x| (x, y))
        };
        let alpha_y = row_y("alpha");
        let beta_y = row_y("beta");
        let gamma_y = row_y("gamma");
        let delta_y = row_y("delta");

        let breakpoint = cell_for(beta_y, "●").expect("beta carries the breakpoint mark");
        assert_eq!(
            buffer[breakpoint].fg, theme.error,
            "the breakpoint mark uses the error token"
        );
        let execution = cell_for(gamma_y, "▶").expect("gamma carries the execution mark");
        assert_eq!(
            buffer[execution].fg, theme.warning,
            "the execution mark uses the warning token"
        );
        for (y, label) in [(alpha_y, "alpha"), (delta_y, "delta")] {
            assert!(
                cell_for(y, "●").is_none() && cell_for(y, "▶").is_none(),
                "{label} carries no debug mark"
            );
        }
        let gamma_text_x = (0..buffer.area.width)
            .find(|x| buffer[(*x, gamma_y)].symbol() == "g")
            .expect("gamma's text starts on its row");
        assert_eq!(
            buffer[(gamma_text_x, gamma_y)].bg,
            theme.selection,
            "the stopped execution line is highlighted across the row"
        );
        assert_ne!(
            buffer[(gamma_text_x, alpha_y)].bg,
            theme.selection,
            "a non-execution line is not highlighted"
        );

        let plain = render_buffer(text, 36, 10, 0, defaults());
        assert!(
            lines_of(&plain)
                .iter()
                .all(|row| !row.contains('●') && !row.contains('▶')),
            "a path absent from the daemon breakpoint list carries no mark"
        );
    }
}
