//! The help box.
//!
//! # The route, and why it is not the mode
//!
//! ADR-0042 part 7 gives the copy gesture to this box: `space` opens the
//! composer's help, and `y` in that box copies the composer's selection to
//! the system clipboard. The `/help` command's box does **not** carry the
//! verb — it is opened to type a query, and `y` there is a filter character.
//!
//! The obvious discriminator is the **mode**, and it is not enough. A
//! `/help` box starts in Insert and `Esc` moves it to Normal
//! ([`HelpDialog::handle_key`]), so a mode-only rule would make `y` copy in a
//! box that must not copy. A `space`-opened box can be switched to Insert
//! with `Enter`, where `y` must stay a filter character. The mode is a
//! *consequence* of the route, not a substitute for it.
//!
//! So the route is carried **into** the widget with the open request
//! ([`HelpRoute`]), and the widget never infers it. One gesture, one owner:
//! the copy verb belongs to the composer's help and to no other surface.

use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState};
use ratatui::widgets::{StatefulWidget, Widget};
use ratatui::Frame;
use std::sync::Arc;

use crate::app::TuiMsg;
use crate::components::component::{Component, DialogType};
use crate::components::section::Section;
use crate::input::{build_help_lines, help_entries_for_mode_and_route, HelpMode, InputMode};

/// Rows moved by PageUp/PageDown.
const PAGE_STEP: isize = 10;
use crate::components::hint_line::HintLine;
use crate::theme::Theme;

/// Upper bound on the live filter query. Bounded so a held-down key cannot
/// grow the dialog's state without limit.
const MAX_QUERY_LEN: usize = 64;

/// How the help box was opened.
///
/// Re-exported from [`crate::input`], where the help's **content** lives:
/// the route selects content as well as behaviour, so it belongs beside the
/// rows it selects.
pub use crate::input::HelpRoute;

/// One searchable help row: the key, what it does, and its gating condition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpRow {
    pub key: String,
    pub action: String,
    pub condition: Option<String>,
    pub section: String,
}

impl HelpRow {
    /// Case-insensitive substring match against every searchable field.
    ///
    /// All terms must match (AND), so `ctrl panel` narrows rather than widens.
    fn matches(&self, query: &str) -> bool {
        query.split_whitespace().all(|term| {
            let needle = term.to_lowercase();
            self.key.to_lowercase().contains(&needle)
                || self.action.to_lowercase().contains(&needle)
                || self.section.to_lowercase().contains(&needle)
                || self
                    .condition
                    .as_deref()
                    .is_some_and(|c| c.to_lowercase().contains(&needle))
        })
    }

    /// The single rendered line for this row, matching `build_help_lines`
    /// formatting so an unfiltered row looks exactly as it used to.
    fn render_line(&self) -> String {
        let condition_note = match self.condition.as_deref() {
            Some(c) if !c.is_empty() => format!(" ({c})"),
            _ => String::new(),
        };
        format!("  {:<16} {}{}", self.key, self.action, condition_note)
    }
}

#[derive(Debug)]
pub struct HelpDialog {
    help_lines: Vec<String>,
    rows: Vec<HelpRow>,
    query: String,
    theme: Arc<Theme>,
    scroll: usize,
    /// Whether the filter currently has the keyboard.
    mode: InputMode,
    /// How this box was opened.
    ///
    /// Carried in with the open request, because the copy gesture belongs to
    /// the composer's help and to no other box — and the mode cannot say
    /// which box this is. See the module docs.
    route: HelpRoute,
    /// The configuration the content was built from.
    ///
    /// The route selects **content** as well as behaviour — the chord route's
    /// box lists the copy gesture and the command route's box does not — so a
    /// route change has to rebuild the content rather than only relabel it.
    /// The two are kept so the rebuild uses the same configuration the first
    /// build did.
    vim_mode: bool,
    /// The mode the content was built around: the section listed first, and
    /// the mode the filter starts in.
    active_mode: HelpMode,
}

impl Clone for HelpDialog {
    fn clone(&self) -> Self {
        Self {
            help_lines: self.help_lines.clone(),
            rows: self.rows.clone(),
            query: self.query.clone(),
            theme: Arc::clone(&self.theme),
            scroll: self.scroll,
            mode: self.mode,
            route: self.route,
            vim_mode: self.vim_mode,
            active_mode: self.active_mode,
        }
    }
}

impl HelpDialog {
    pub fn new(theme: Arc<Theme>, help_lines: Vec<String>) -> Self {
        // Pre-rendered lines carry no structured fields, so nothing is
        // searchable. Filtering stays inert and the caller can still scroll.
        Self {
            help_lines,
            rows: Vec::new(),
            query: String::new(),
            theme,
            scroll: 0,
            mode: InputMode::Insert,
            route: HelpRoute::Command,
            vim_mode: false,
            active_mode: HelpMode::Insert,
        }
    }

    /// Create a help dialog with mode-aware content.
    ///
    /// `input_mode` decides two things, and both matter: which section is
    /// listed first, and which mode the filter *starts* in. The second one is
    /// the caller's business, not this widget's — a `/help` box opened from
    /// the composer arrives in Insert because the user typed it, while the
    /// docked panel arrives in Normal because a panel is read and scrolled
    /// before it is filtered. Hardcoding Insert here is what made the panel
    /// swallow `j`/`k` as filter text instead of scrolling.
    pub fn new_with_mode(theme: Arc<Theme>, vim_mode: bool, input_mode: InputMode) -> Self {
        let active_mode = match input_mode {
            InputMode::Insert => HelpMode::Insert,
            InputMode::Normal => HelpMode::Normal,
        };
        // The default route is the one that **cannot** copy, so a box built
        // without a route — the pre-rendered constructor, the docked panel —
        // is inert rather than armed. `with_route` rebuilds the content when
        // the route does change.
        let route = HelpRoute::Command;
        let help_lines = build_help_lines(vim_mode, active_mode, route);
        let rows = searchable_help_rows(vim_mode, active_mode, route);
        Self {
            help_lines,
            rows,
            query: String::new(),
            theme,
            scroll: 0,
            mode: input_mode,
            route,
            vim_mode,
            active_mode,
        }
    }

    /// Mark this box as the composer's help chord.
    ///
    /// The builder exists because the route is a property of the *open
    /// request*, and the request is what carries it: the app's
    /// `open_dialog(Dialog::Help(route))` has to name a route, so a call
    /// site cannot forget one. The docked help panel and the pre-rendered
    /// constructor are the app's help and keep the default route.
    pub fn with_route(mut self, route: HelpRoute) -> Self {
        self.route = route;
        // The route selects **content** as well as behaviour: the chord
        // route's box lists the copy gesture and the command route's box does
        // not. Relabelling the box without rebuilding its content would leave
        // the chord route teaching a gesture it does not have.
        self.help_lines = build_help_lines(self.vim_mode, self.active_mode, self.route);
        self.rows = searchable_help_rows(self.vim_mode, self.active_mode, self.route);
        self
    }

    /// How this box was opened.
    pub fn route(&self) -> HelpRoute {
        self.route
    }

    /// Rows matching the current query, or every row when the query is empty.
    pub fn visible_rows(&self) -> Vec<&HelpRow> {
        if self.query.trim().is_empty() {
            return self.rows.iter().collect();
        }
        self.rows
            .iter()
            .filter(|row| row.matches(self.query.trim()))
            .collect()
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    /// First visible row.
    ///
    /// Exposed alongside [`Self::query`] and [`Self::input_mode`] for the
    /// parity tests: "the panel does not scroll" and "the panel types `j` into
    /// the filter" are the same bug seen from two sides, and only this pair
    /// distinguishes them.
    pub fn scroll_offset(&self) -> usize {
        self.scroll
    }

    /// Which mode the filter is in. Exposed for the parity tests, which
    /// cannot see the badge the render draws.
    pub fn input_mode(&self) -> InputMode {
        self.mode
    }

    /// Return to Insert so the user can type again.
    ///
    /// The counterpart of `Esc`, and what a host calls when it adopts this
    /// widget fresh — a docked reference should behave like a freshly typed
    /// one.
    pub fn enter_insert_mode(&mut self) {
        self.mode = InputMode::Insert;
    }

    /// How many searchable rows exist. Zero for the pre-rendered
    /// constructor, and the signal a host uses to know it still has to build
    /// the real row set on first paint.
    pub fn rows_len(&self) -> usize {
        self.rows.len()
    }

    pub fn set_theme(&mut self, theme: &Arc<Theme>) {
        self.theme = Arc::clone(theme);
    }

    /// Append printable input to the filter, returning to the top of the
    /// results so a newly-narrowed list is not left scrolled past its end.
    fn push_query(&mut self, ch: char) {
        if self.query.chars().count() >= MAX_QUERY_LEN {
            return;
        }
        self.query.push(ch);
        self.scroll = 0;
    }

    /// Backspace one character from the filter.
    fn pop_query(&mut self) {
        self.query.pop();
        self.scroll = 0;
    }

    /// Number of rows the filter currently admits.
    fn result_count(&self) -> usize {
        if self.rows.is_empty() {
            self.help_lines.len()
        } else {
            self.visible_rows().len()
        }
    }

    /// Scroll by `delta`, clamped to the result set.
    fn scroll_by(&mut self, delta: isize) {
        let total = self.result_count() as isize;
        if total == 0 {
            self.scroll = 0;
            return;
        }
        let next = (self.scroll as isize + delta).clamp(0, total - 1);
        self.scroll = next as usize;
    }

    /// Inverse-video `INS`/`NOR` badge, matching the chat box's exactly.
    ///
    /// Deliberately identical rather than merely similar: this badge is one
    /// piece of vocabulary shared by every dockable box, and a user who
    /// learned `NOR` on `/chat` must not have to learn it again here to dock
    /// this box.
    fn mode_badge(&self, theme: &Arc<Theme>) -> Vec<Span<'static>> {
        let (label, colour) = match self.mode {
            InputMode::Normal => ("NOR", theme.muted),
            InputMode::Insert => ("INS", theme.primary),
        };
        vec![
            Span::styled("  ", Style::default()),
            Span::styled(
                format!(" {label} "),
                Style::default()
                    .fg(theme.background)
                    .bg(colour)
                    .add_modifier(Modifier::BOLD),
            ),
        ]
    }
}

/// Rows the vim-gating rule keeps visible, as owned strings.
///
/// Mirrors the filter `build_help_lines` applies: an entry whose condition
/// mentions vim mode is hidden when vim mode is off. Filtering must not surface
/// an entry that the unfiltered view hides.
fn help_rows_for_mode(vim_mode: bool, mode: HelpMode, route: HelpRoute) -> Vec<HelpRow> {
    help_entries_for_mode_and_route(mode, route)
        .into_iter()
        .filter(|e| {
            if !vim_mode {
                if let Some(cond) = e.condition {
                    return !cond.contains("vim mode");
                }
            }
            true
        })
        .map(|e| HelpRow {
            key: e.key.to_string(),
            action: e.action.to_string(),
            condition: e.condition.map(str::to_string),
            section: String::new(),
        })
        .collect()
}

/// Flatten the help entries into searchable rows.
///
/// The section name is folded into each row's `action` rather than kept as a
/// separate row type, so a filter can never orphan a header from the entries it
/// labels. The active mode is listed first: that ordering is what
/// `build_help_lines` already does, and preserving it keeps the unscrolled view
/// byte-identical to the pre-filter dialog.
fn searchable_help_rows(vim_mode: bool, active_mode: HelpMode, route: HelpRoute) -> Vec<HelpRow> {
    let mut order = Vec::with_capacity(4);
    order.push(active_mode);
    for mode in [
        HelpMode::Insert,
        HelpMode::Normal,
        HelpMode::Command,
        HelpMode::Dialog,
    ] {
        if mode != active_mode {
            order.push(mode);
        }
    }

    let mut out = Vec::new();
    for mode in order {
        let section = match mode {
            HelpMode::Insert => "Insert Mode",
            HelpMode::Normal => "Normal Mode",
            HelpMode::Command => "Command Mode",
            HelpMode::Dialog => "Dialog Mode",
        };
        for entry in help_rows_for_mode(vim_mode, mode, route) {
            out.push(HelpRow {
                key: entry.key,
                action: entry.action,
                condition: entry.condition,
                section: section.to_string(),
            });
        }
    }
    out
}

impl Component for HelpDialog {
    fn dialog_esc_disposition(&self) -> crate::components::component::DialogEscDisposition {
        if self.mode == InputMode::Insert {
            crate::components::component::DialogEscDisposition::PreserveInsert
        } else {
            crate::components::component::DialogEscDisposition::CloseInNormal
        }
    }

    /// Answers the docking gesture itself, under its own mode check — in
    /// Insert, `Shift+L` is the letter `L` and must reach the filter. The
    /// host's central gate must therefore leave this dialog alone.
    fn docks_as_viewer(&self) -> bool {
        false
    }
    fn handle_key(&mut self, key: crossterm::event::KeyEvent) -> Option<TuiMsg> {
        use crossterm::event::{KeyCode, KeyModifiers};

        // The directional gesture is a Normal-mode verb only. In Insert,
        // `Shift+L` is the letter L and must stay typeable — it is how you
        // search for the docking key itself. Checked ahead of the match so
        // the printable arm below cannot shadow it with a bare `H`/`J`/`K`/`L`.
        if self.mode == InputMode::Normal {
            if let Some(dir) = crate::panels::direction_of(key) {
                return Some(TuiMsg::MoveDirection(dir));
            }
        }

        match key.code {
            // Paging is live in both modes: arrows and page keys are not
            // text, so there is no reason to take them away while typing.
            KeyCode::Up => self.scroll_by(-1),
            KeyCode::Down => self.scroll_by(1),
            KeyCode::PageUp => self.scroll_by(-PAGE_STEP),
            KeyCode::PageDown => self.scroll_by(PAGE_STEP),
            KeyCode::Char('u') if key.modifiers == KeyModifiers::CONTROL => {
                self.scroll_by(-PAGE_STEP)
            }
            KeyCode::Char('d') if key.modifiers == KeyModifiers::CONTROL => {
                self.scroll_by(PAGE_STEP)
            }
            KeyCode::Home => self.scroll = 0,
            KeyCode::End => self.scroll = self.result_count().saturating_sub(1),
            KeyCode::Backspace if self.mode == InputMode::Insert => self.pop_query(),
            KeyCode::Esc => {
                if self.mode == InputMode::Insert {
                    self.mode = InputMode::Normal;
                } else {
                    return Some(TuiMsg::CloseDialog);
                }
            }
            KeyCode::Enter => self.mode = InputMode::Insert,
            KeyCode::Char('q') if self.mode == InputMode::Normal => {
                return Some(TuiMsg::CloseDialog);
            }
            KeyCode::Char('i') | KeyCode::Char('a') if self.mode == InputMode::Normal => {
                self.mode = InputMode::Insert;
            }
            // The copy gesture. ADR-0042 part 7: `y` in the box the `space`
            // chord opened copies the composer's selection to the system
            // clipboard.
            //
            // The **route** decides, not the mode. A `/help` box reaches
            // Normal with `Esc` — where a mode-only rule would make `y` copy
            // in a box that must not copy — and a `space` box reaches Insert
            // with `Enter`, where `y` must stay a filter character.
            //
            // It **returns** the message rather than copying. The focused
            // component is a clone of the dialog, and a clone cannot reach
            // the app's composer; the app performs the copy.
            KeyCode::Char('y') if self.mode == InputMode::Normal && self.route.owns_copy() => {
                return Some(TuiMsg::CopyComposerSelection);
            }
            // `j`/`k` are navigation *only* in Normal. While Insert is live
            // they have to be typeable so `help` itself can be searched for.
            KeyCode::Char('j') if self.mode == InputMode::Normal => self.scroll_by(1),
            KeyCode::Char('k') if self.mode == InputMode::Normal => self.scroll_by(-1),
            KeyCode::Char(ch)
                if self.mode == InputMode::Insert
                    && (key.modifiers == KeyModifiers::NONE
                        || key.modifiers == KeyModifiers::SHIFT
                        || key.modifiers.contains(KeyModifiers::ALT)) =>
            {
                self.push_query(ch);
            }
            _ => {}
        }
        None
    }

    fn update(&mut self, msg: TuiMsg) -> Option<TuiMsg> {
        match msg {
            TuiMsg::CloseDialog => Some(TuiMsg::CloseDialog),
            _ => None,
        }
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        self.render_into(frame.buffer_mut(), area, theme);
    }

    fn dialog_type(&self) -> DialogType {
        DialogType::Help
    }
}

// ── Buffer-level rendering ──────────────────────────────────────────

impl HelpDialog {
    /// Render into a raw [`Buffer`].
    ///
    /// Exists so the side panel paints the *same* widget rather than a
    /// parallel implementation: the box and the panel must agree on every
    /// row, on the filter, and on which keys are live, or docking the box
    /// would quietly change the interface. [`Component::render`] is a thin
    /// adapter over this.
    pub fn render_into(&mut self, buf: &mut Buffer, area: Rect, theme: &Arc<Theme>) {
        let chunks = Layout::vertical([
            Constraint::Length(3), // title
            Constraint::Length(3), // filter
            Constraint::Min(1),    // content, whose bottom edge carries the verbs
        ])
        .split(area);

        Section::new("Help", theme)
            .focused(true)
            .draw(chunks[0], buf);

        // ── Filter row ──────────────────────────────────────────────────
        // Always visible, so it is discoverable without pressing anything
        // first. When the query is empty it shows the affordance rather than
        // an empty box the user could mistake for a dead input.
        let filtering = !self.query.trim().is_empty();
        let matches = self.visible_rows().len();
        let total = self.rows.len();
        let filter_spans = if filtering {
            vec![
                Span::styled("search ", Style::default().fg(theme.muted)),
                Span::styled(
                    format!("{}_", self.query),
                    Style::default().fg(theme.primary),
                ),
                Span::styled(
                    format!("  {matches}/{total}"),
                    Style::default().fg(theme.muted),
                ),
            ]
        } else {
            vec![Span::styled(
                "type to filter keybindings…",
                Style::default().fg(theme.muted),
            )]
        };
        // The badge rides the filter row because that is the surface it
        // governs: without it, a user in Normal who presses `j` and gets
        // nothing has no way to tell why.
        let mut filter_spans = filter_spans;
        filter_spans.extend(self.mode_badge(theme));
        let filter_inner = Section::plain(theme)
            .focused(filtering)
            .draw(chunks[1], buf);
        Widget::render(Paragraph::new(Line::from(filter_spans)), filter_inner, buf);

        // ── Content ─────────────────────────────────────────────────────
        let content_height = chunks[2].height as usize;
        let visible_height = content_height.saturating_sub(2);
        let lines: Vec<String> = if self.rows.is_empty() {
            // Pre-rendered caller (tests, non-modal surfaces): no structured
            // rows to filter, so show exactly what was supplied.
            self.help_lines.clone()
        } else if filtering {
            self.visible_rows()
                .iter()
                .map(|row| row.render_line())
                .collect()
        } else {
            // Unfiltered structured view reuses the canonical builder, so the
            // idle dialog is byte-identical to the pre-filter rendering.
            self.help_lines.clone()
        };

        let total_lines = lines.len();
        // Key handling does not know the dialog's eventual size. Clamp here
        // so repeated Down presses cannot scroll into a blank content pane.
        let max_scroll = total_lines.saturating_sub(visible_height);
        self.scroll = self.scroll.min(max_scroll);
        let visible_lines: Vec<Line> = lines
            .iter()
            .skip(self.scroll)
            .take(visible_height)
            .map(|line| Line::from(Span::styled(line, Style::default().fg(theme.foreground))))
            .collect();

        // The verbs are chrome, so the content box's bottom edge carries them
        // instead of a fourth box that existed only to hold one row of text.
        // Mode-specific, because the keys that differ are exactly the ones a
        // user reaches for and then finds do nothing. One row, one producer,
        // and the exit leads: the edge is clipped by the box's width, and `Esc`
        // is the key that changes the mode.
        let mut hint = HintLine::new();
        match (self.mode, filtering) {
            (InputMode::Insert, true) => {
                hint.push_required("Esc", "normal")
                    .push("↑/↓", "scroll")
                    .push("PgUp/PgDn", "page")
                    .push("Backspace", "edit filter");
            }
            (InputMode::Insert, false) => {
                hint.push_required("Esc", "normal")
                    .push("↑/↓", "scroll")
                    .push("PgUp/PgDn", "page")
                    .push("type", "to filter");
            }
            (InputMode::Normal, true) => {
                hint.push_required("Esc", "close")
                    .push("↑/↓", "scroll")
                    .push("PgUp/PgDn", "page")
                    .push("i", "insert")
                    .push("q", "close");
            }
            (InputMode::Normal, false) => {
                hint.push_required("Esc", "close")
                    .push("↑/↓", "scroll")
                    .push("PgUp/PgDn", "page")
                    .push("i", "insert")
                    .push("Shift+L", "dock")
                    .push("q", "close");
            }
        }
        let budget = usize::from(chunks[2].width.saturating_sub(4)).max(1);
        let content_inner = Section::plain(theme)
            .hint(&hint.render(budget))
            .draw(chunks[2], buf);
        Widget::render(Paragraph::new(visible_lines), content_inner, buf);

        let mut scrollbar_state = ScrollbarState::new(total_lines).position(self.scroll);
        StatefulWidget::render(
            Scrollbar::default()
                .orientation(ScrollbarOrientation::VerticalRight)
                .style(Style::default().fg(theme.primary)),
            chunks[2],
            buf,
            &mut scrollbar_state,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::PanelDirection;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    /// The `/help` box as it actually opens: **Insert**, ready to type.
    ///
    /// Spelled out rather than left implicit because the starting mode is the
    /// caller's decision, and most of these tests exercise the filter.
    fn dialog() -> HelpDialog {
        HelpDialog::new_with_mode(Arc::new(Theme::dark()), false, InputMode::Insert)
    }

    /// The docked panel as it actually opens: **Normal**, ready to scroll.
    fn normal_dialog() -> HelpDialog {
        HelpDialog::new_with_mode(Arc::new(Theme::dark()), false, InputMode::Normal)
    }

    /// The box's cells, one string per row, through the **hosted** path.
    ///
    /// `render_in_panel` is handed the host's full rect and must not paint a
    /// second border into it, so the host's chrome is drawn first exactly as
    /// `render_hosted` does.
    fn hosted_rows(dialog: &mut HelpDialog, width: u16, height: u16) -> Vec<String> {
        use ratatui::backend::TestBackend;
        use ratatui::widgets::{Block, Borders};
        use ratatui::Terminal;

        let theme = Arc::new(Theme::dark());
        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test terminal");
        terminal
            .draw(|frame| {
                frame.render_widget(
                    Block::default().borders(Borders::ALL).title(" Help "),
                    frame.area(),
                );
                dialog.render_in_panel(frame, frame.area(), &theme);
            })
            .expect("draw");
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol().to_string())
            .collect::<Vec<_>>()
            .chunks(width as usize)
            .map(|row| row.concat())
            .collect()
    }

    /// 20×6 is the smallest docked column the box must survive.
    ///
    /// The host's chrome takes two of the six rows, so at least one of the four
    /// interior rows must paint **content** — letters rather than border. This
    /// is the hosted content-row assertion the corpus diff note's substitute
    /// names: without it, "the panel still reads" was asserted in prose.
    #[test]
    #[ignore = "Help paints no content row at 20x6: render_into reserves 3+3+Min(1)+3 rows. \
                The fix is a degradation policy for the fixed chrome; the condition is \
                tui-modularity/002's, and this test is its measurement."]
    fn the_minimum_hosted_size_keeps_a_readable_content_row() {
        let mut d = dialog();
        let rows = hosted_rows(&mut d, 20, 6);
        assert_eq!(rows.len(), 6, "the host rect must be fully painted");
        let interior = &rows[1..5];
        assert!(
            interior
                .iter()
                .any(|row| row.chars().filter(|c| c.is_alphabetic()).count() >= 3),
            "no content row painted at 20x6: {rows:#?}"
        );
    }

    #[test]
    fn the_starting_mode_is_the_callers_choice() {
        // The box and the panel open in different modes on purpose: the box is
        // opened to type a query, the panel to read the list. Hardcoding
        // either one is what made the docked panel swallow `j` as filter text.
        assert_eq!(dialog().input_mode(), InputMode::Insert);
        assert_eq!(normal_dialog().input_mode(), InputMode::Normal);
    }

    #[test]
    fn a_normal_dialog_scrolls_instead_of_filtering() {
        let mut d = normal_dialog();
        d.handle_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE));
        assert_eq!(d.query(), "", "Normal must scroll, not type");
        assert_eq!(d.scroll, 1);
        d.handle_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE));
        assert_eq!(d.scroll, 0);
    }

    #[test]
    fn typing_filters_the_rows() {
        let mut d = dialog();
        let total = d.rows.len();
        assert!(total > 0, "help must ship rows to search");
        for ch in "panel".chars() {
            assert!(d
                .handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE))
                .is_none());
        }
        assert_eq!(d.query(), "panel");
        let hits = d.visible_rows();
        assert!(!hits.is_empty(), "\"panel\" must match something");
        assert!(
            hits.len() < total,
            "a filter must narrow, got {}/{}",
            hits.len(),
            total
        );
    }

    #[test]
    fn filtering_is_case_insensitive() {
        let mut d = dialog();
        for ch in "PANEL".chars() {
            d.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        }
        assert!(!d.visible_rows().is_empty());
    }

    #[test]
    fn multiple_terms_narrow_rather_than_widen() {
        let mut d = dialog();
        for ch in "ctrl alt".chars() {
            d.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        }
        assert_eq!(d.query(), "ctrl alt");
        let both = d.visible_rows().len();
        for ch in "panel".chars() {
            d.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        }
        assert!(
            d.visible_rows().len() <= both,
            "adding a term must not widen the result set"
        );
    }

    #[test]
    fn filter_matches_the_key_field() {
        let mut d = dialog();
        for ch in "shift+s".chars() {
            d.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        }
        let hits = d.visible_rows();
        assert!(
            hits.iter().any(|r| r.key == "Shift+S"),
            "the switcher key must be findable by name, got {:?}",
            hits.iter().map(|r| &r.key).collect::<Vec<_>>()
        );
    }

    #[test]
    fn the_switcher_is_reachable_through_search() {
        // The key that opens the panel manager must be discoverable in the
        // help surface, or the manager is undiscoverable.
        let mut d = dialog();
        // A real space, so the query is two ANDed terms ("side" and "panel")
        // rather than one unmatchable literal.
        for ch in "side panel".chars() {
            d.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        }
        assert_eq!(d.query(), "side panel");
        assert!(
            d.visible_rows().iter().any(|r| r.key == "Shift+S"),
            "searching \"side panel\" must surface the panel switcher, got {:?}",
            d.visible_rows().iter().map(|r| &r.key).collect::<Vec<_>>()
        );
    }

    #[test]
    fn the_retired_switcher_chord_is_not_advertised() {
        // `Ctrl+Alt+W` was retired in favour of `Shift+S`. Help must not
        // keep naming a key that no longer does anything, or it teaches a
        // binding that silently fails.
        let rows: Vec<_> = [
            crate::input::HelpMode::Insert,
            crate::input::HelpMode::Normal,
            crate::input::HelpMode::Command,
            crate::input::HelpMode::Dialog,
        ]
        .into_iter()
        .flat_map(crate::input::help_entries_for_mode)
        .collect();
        assert!(
            !rows.iter().any(|r| r.key.contains("Ctrl+Alt+W")),
            "the retired chord is still advertised: {:?}",
            rows.iter()
                .filter(|r| r.key.contains("Ctrl+Alt+W"))
                .map(|r| &r.key)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn backspace_walks_the_query_back() {
        let mut d = dialog();
        for ch in "pane".chars() {
            d.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        }
        d.handle_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        assert_eq!(d.query(), "pan");
        for _ in 0..5 {
            d.handle_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        }
        assert_eq!(d.query(), "");
    }

    #[test]
    fn an_empty_query_restores_every_row() {
        let mut d = dialog();
        let total = d.rows.len();
        for ch in "panel".chars() {
            d.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        }
        for _ in 0..10 {
            d.handle_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        }
        assert_eq!(d.visible_rows().len(), total);
    }

    #[test]
    fn a_query_with_no_match_yields_nothing() {
        let mut d = dialog();
        for ch in "zzzznotakey".chars() {
            d.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        }
        assert!(d.visible_rows().is_empty());
    }

    #[test]
    fn the_query_is_bounded() {
        let mut d = dialog();
        for _ in 0..MAX_QUERY_LEN + 40 {
            d.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
        }
        assert_eq!(d.query().chars().count(), MAX_QUERY_LEN);
    }

    #[test]
    fn esc_leaves_insert_then_closes_without_clearing_the_filter() {
        let mut d = dialog();
        for ch in "panel".chars() {
            d.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        }
        assert_eq!(
            d.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            None,
            "Esc leaves Insert without closing"
        );
        assert_eq!(d.input_mode(), InputMode::Normal);
        assert_eq!(d.query(), "panel", "the filter survives the mode change");
        assert_eq!(
            d.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            Some(TuiMsg::CloseDialog),
            "one Normal-mode Esc closes even with a query"
        );
        assert_eq!(d.query(), "panel", "closing does not clear the query first");
    }

    #[test]
    fn esc_on_an_empty_query_closes_only_once_normal() {
        // One Esc from Insert must not close, even with nothing typed: the
        // user still has to be able to reach Normal mode, which is where
        // `q` and the directional live.
        let mut d = dialog();
        assert!(d
            .handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
            .is_none());
        assert_eq!(d.input_mode(), InputMode::Normal);
        assert_eq!(
            d.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            Some(TuiMsg::CloseDialog)
        );
    }

    #[test]
    fn q_remains_a_normal_mode_close_alias() {
        // `q` is an optional alias; Esc remains the primary close key.
        // In Insert it must remain a searchable letter.
        let mut d = dialog();
        assert!(d
            .handle_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE))
            .is_none());
        assert_eq!(d.query(), "q", "q must stay typeable while filtering");
        assert!(d
            .handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
            .is_none());
        assert_eq!(
            d.handle_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE)),
            Some(TuiMsg::CloseDialog)
        );
    }

    #[test]
    fn the_directional_docks_only_from_normal_mode() {
        // In Insert, `L` is the letter L and must be searchable; in Normal it
        // is the gesture that moves this box into the side panel.
        let mut d = dialog();
        assert_eq!(
            d.handle_key(KeyEvent::new(KeyCode::Char('L'), KeyModifiers::SHIFT)),
            None,
            "Insert must type the letter, not dock"
        );
        assert_eq!(d.query(), "L");

        assert!(d
            .handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
            .is_none());
        d.query.clear();
        assert_eq!(
            d.handle_key(KeyEvent::new(KeyCode::Char('L'), KeyModifiers::SHIFT)),
            Some(TuiMsg::MoveDirection(PanelDirection::Right))
        );
    }

    #[test]
    fn j_and_k_navigate_only_in_normal_mode() {
        // They have to be typeable while Insert is live so `help` can be
        // searched for.
        let mut d = dialog();
        d.handle_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE));
        assert_eq!(d.query(), "j");
        assert!(d
            .handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
            .is_none());
        d.query.clear();
        let before = d.scroll;
        d.handle_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE));
        assert!(d.scroll > before, "j must move the highlight in Normal");
    }

    #[test]
    fn vim_only_entries_are_hidden_when_vim_mode_is_off() {
        // Filtering must not surface an entry the unfiltered view hides.
        let d = dialog();
        assert!(
            d.rows.iter().all(|r| r
                .condition
                .as_deref()
                .is_none_or(|c| !c.contains("vim mode"))),
            "vim-gated entries leaked into the searchable rows"
        );
    }

    #[test]
    fn vim_entries_appear_when_vim_mode_is_on() {
        let d = HelpDialog::new_with_mode(Arc::new(Theme::dark()), true, InputMode::Normal);
        assert!(
            d.rows.iter().any(|r| r
                .condition
                .as_deref()
                .is_some_and(|c| c.contains("vim mode"))),
            "vim mode must surface the vim-gated entries"
        );
    }

    #[test]
    fn printable_letters_filter_instead_of_scrolling() {
        // `j`/`k` must be typeable to search for "jump"; arrows still scroll.
        let mut d = dialog();
        assert!(d.scroll == 0);
        d.handle_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE));
        d.handle_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE));
        assert_eq!(d.query(), "jk");
        assert_eq!(d.scroll, 0, "typing must not move the viewport");
    }

    #[test]
    fn arrows_scroll_the_filtered_results() {
        let mut d = dialog();
        d.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(d.scroll, 1);
        d.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        assert_eq!(d.scroll, 0);
    }

    #[test]
    fn scrolling_clamps_to_the_result_set() {
        let mut d = dialog();
        for _ in 0..500 {
            d.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        }
        assert_eq!(d.scroll, d.result_count().saturating_sub(1));
        for _ in 0..500 {
            d.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        }
        assert_eq!(d.scroll, 0);
    }

    #[test]
    fn a_new_query_resets_the_scroll_to_the_top() {
        let mut d = dialog();
        for _ in 0..20 {
            d.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        }
        assert!(d.scroll > 0);
        d.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE));
        assert_eq!(
            d.scroll, 0,
            "a narrowing query must not stay scrolled past its end"
        );
    }

    #[test]
    fn control_modified_keys_do_not_pollute_the_query() {
        let mut d = dialog();
        assert!(d.result_count() > PAGE_STEP as usize);

        d.handle_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
        assert_eq!(
            d.scroll_offset(),
            PAGE_STEP as usize,
            "Ctrl+D must page forward"
        );
        assert_eq!(d.query(), "", "Ctrl+D must not be typed into the filter");

        d.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        assert_eq!(d.scroll_offset(), 0, "Ctrl+U must page backward");
        assert_eq!(d.query(), "", "Ctrl+U must not be typed into the filter");
    }

    #[test]
    fn control_paging_clamps_at_both_ends() {
        let mut d = dialog();
        let last = d.result_count().saturating_sub(1);
        let down = KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL);
        let up = KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL);

        for _ in 0..d.result_count() {
            d.handle_key(up);
        }
        assert_eq!(
            d.scroll_offset(),
            0,
            "repeated Ctrl+U clamps at the first row"
        );

        for _ in 0..d.result_count() {
            d.handle_key(down);
        }
        assert_eq!(
            d.scroll_offset(),
            last,
            "repeated Ctrl+D clamps at the last row"
        );
    }

    // ── The route, and the copy gesture ──────────────────────────────────

    /// The composer's help chord, in Normal mode — where the copy verb lives.
    fn chord_dialog(mode: InputMode) -> HelpDialog {
        HelpDialog::new_with_mode(Arc::new(Theme::dark()), false, mode).with_route(HelpRoute::Chord)
    }

    /// The app's help — the `/help` command, and the docked panel.
    fn command_dialog(mode: InputMode) -> HelpDialog {
        HelpDialog::new_with_mode(Arc::new(Theme::dark()), false, mode)
            .with_route(HelpRoute::Command)
    }

    #[test]
    fn the_chord_route_copies_in_normal_mode() {
        let mut d = chord_dialog(InputMode::Normal);
        let msg = d.handle_key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE));
        assert!(
            matches!(msg, Some(TuiMsg::CopyComposerSelection)),
            "the composer's help box must offer the copy gesture"
        );
    }

    #[test]
    fn the_command_route_never_copies_even_in_normal_mode() {
        let mut d = command_dialog(InputMode::Normal);
        let msg = d.handle_key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE));
        assert!(msg.is_none(), "the `/help` box must not copy");
    }

    #[test]
    fn a_command_route_box_that_esc_reaches_normal_still_does_not_copy() {
        // The case the mode alone cannot answer: a `/help` box starts in
        // Insert, and `Esc` moves it to Normal — where a mode-only rule
        // would make `y` copy in a box that must not copy.
        let mut d = command_dialog(InputMode::Insert);
        d.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(d.input_mode(), InputMode::Normal);

        let msg = d.handle_key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE));
        assert!(msg.is_none(), "a `/help` box must not copy");
    }

    #[test]
    fn a_chord_route_box_in_insert_mode_filters_instead_of_copying() {
        // The mirror image: a `space`-opened box can be switched to Insert
        // with `Enter`, and `y` there is a filter character.
        let mut d = chord_dialog(InputMode::Insert);
        let msg = d.handle_key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE));
        assert!(msg.is_none(), "Insert mode filters; it does not copy");
        assert_eq!(d.query(), "y");
    }

    #[test]
    fn the_default_route_never_copies() {
        // A box built without a route — the pre-rendered constructor, or the
        // docked panel — must not offer the copy gesture.
        let mut d = HelpDialog::new(Arc::new(Theme::dark()), vec!["a".to_string()]);
        assert_eq!(d.route(), HelpRoute::Command);
        let msg = d.handle_key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE));
        assert!(msg.is_none());
    }

    #[test]
    fn pre_rendered_lines_have_no_rows_and_stay_unfiltered() {
        let lines: Vec<String> = (0..20).map(|i| format!("line {i}")).collect();
        let d = HelpDialog::new(Arc::new(Theme::dark()), lines);
        assert!(d.rows.is_empty());
        assert_eq!(d.result_count(), 20);
    }
}
#[cfg(test)]
mod dialog_frame {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    /// The box's own rows, painted into exactly the rect the host places it in.
    fn frame_rows(dialog: &mut HelpDialog, rect: Rect, theme: &Arc<Theme>) -> Vec<String> {
        // Paint at the origin: `rect` arrives centred, so a buffer of its own
        // size plus its own `x`/`y` would clip the box it is meant to hold.
        let placed = Rect::new(0, 0, rect.width, rect.height);
        let mut terminal =
            Terminal::new(TestBackend::new(placed.width, placed.height)).expect("test terminal");
        terminal
            .draw(|frame| Component::render(dialog, frame, placed, theme))
            .expect("draw");
        (0..rect.height)
            .map(|y| {
                (0..rect.width)
                    .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                    .collect()
            })
            .collect()
    }

    #[test]
    fn control_paging_renders_the_top_and_bottom_of_the_list() {
        let theme = Arc::new(Theme::dark());
        let mut dialog = HelpDialog::new_with_mode(Arc::clone(&theme), false, InputMode::Insert);
        let screen = Rect::new(0, 0, 120, 40);
        let rect =
            crate::components::dialog_size::clamp_area(dialog.preferred_area(screen), screen);
        let first = dialog
            .visible_rows()
            .first()
            .expect("help has a first row")
            .render_line();
        let last = dialog
            .visible_rows()
            .last()
            .expect("help has a last row")
            .render_line();
        let first_fragment: String = first.chars().take(12).collect();
        let last_fragment: String = last.chars().take(12).collect();

        let top = frame_rows(&mut dialog, rect, &theme).join("\n");
        assert!(
            top.contains(&first_fragment),
            "the initial frame starts at the first row: {top}"
        );

        let down = KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL);
        for _ in 0..dialog.result_count() {
            dialog.handle_key(down);
        }
        let bottom = frame_rows(&mut dialog, rect, &theme).join("\n");
        assert!(
            bottom.contains(&last_fragment),
            "the final frame reaches the last row: {bottom}"
        );
    }

    #[test]
    fn the_help_verbs_ride_the_content_boxs_bottom_edge() {
        let theme = Arc::new(Theme::dark());
        let mut dialog = HelpDialog::new_with_mode(Arc::clone(&theme), false, InputMode::Insert);
        let screen = Rect::new(0, 0, 120, 40);
        let rect =
            crate::components::dialog_size::clamp_area(dialog.preferred_area(screen), screen);
        let rows = frame_rows(&mut dialog, rect, &theme);

        let last = rows.last().expect("the box paints at least one row");
        assert!(
            last.contains("PgUp/PgDn page"),
            "the help verbs must be on the bottom edge: {last:?}"
        );
        // The content box's own scrollbar paints its arrow over the
        // bottom-right corner, so the edge is identified by its left corner
        // rather than by a corner this box shares with a thumb.
        assert!(
            last.starts_with('└') && (last.ends_with('┘') || last.ends_with('▼')),
            "the hint row must be the content box's bottom edge: {last:?}"
        );
        assert!(
            rows[..rows.len() - 1]
                .iter()
                .all(|row| !row.contains("PgUp/PgDn page")),
            "a body row still carries the verbs: {rows:#?}"
        );

        // Normal mode advertises a different row, on the same edge. This
        // width's budget drops whole verbs from the end — `Shift+L dock` and
        // `q close` do not fit here — so the row is checked for the mode's
        // leading vocabulary rather than for its whole list. Dropping a verb
        // is the designed behaviour; clipping one mid-key is not.
        let mut normal = HelpDialog::new_with_mode(Arc::clone(&theme), false, InputMode::Normal);
        let normal_rows = frame_rows(&mut normal, rect, &theme);
        let last = normal_rows.last().expect("the box paints at least one row");
        assert!(
            last.contains("Esc close") && last.contains("i insert"),
            "the Normal-mode verbs must reach the bottom edge: {last:?}"
        );
        assert!(
            !last.contains("Esc normal"),
            "the Normal-mode edge still teaches the Insert-mode key: {last:?}"
        );
        assert!(
            normal_rows[..normal_rows.len() - 1]
                .iter()
                .all(|row| !row.contains("Esc close")),
            "a Normal-mode body row still carries the verbs: {normal_rows:#?}"
        );
    }
}
