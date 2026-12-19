//! The panel manager: pick what the side column shows, and bind a hotkey to it.
//!
//! ## Interaction
//!
//! **Normal** (how it opens — the manager is reached with `Shift+S`, a
//! Normal-mode chord, and is read before it is typed into):
//!
//! * **`j`/`k`, `↑`/`↓`** — move the highlight.
//! * **`Shift+H/J/L`, `Shift+←/→/↓`** — put the highlighted panel on that
//!   edge. This is the point of the mode: "where does it live" becomes the same
//!   gesture it is in the main buffer, so arriving on an edge is one key.
//!   There is no `Shift+K` — `PanelPlacement` has no top edge, so
//!   `named_by(PanelDirection::Up)` is `None` on every press; the footer names
//!   the edges that exist, and `handle_key` records why.
//! * **`Enter`** — load the highlighted panel onto the bracketed edge.
//! * **`1`-`9`, `0`** — bind the highlighted panel to that digit.
//! * **`p`** — step the bracketed edge to the next one.
//! * **`i`/`a`** — start typing a filter.
//!
//! **Insert** (for the filter):
//!
//! * **type** — filter, same as `/help`.
//! * **`Backspace`** — edit the filter.
//! * **`Esc`** — back to Normal with the filter intact.
//!
//! `Esc` from Normal closes in one press, discarding the filter. `Esc` from
//! Insert returns to Normal with the filter intact.
//!
//! Why the directional needed a mode of its own: `Shift+H` is the letter `H`.
//! Resolving it as "dock" unconditionally is safe in a viewer box with no
//! filter and wrong in one with a query buffer, where the user may be typing
//! `http` into the filter. Gating it on Normal is the same rule `HelpDialog`,
//! `/models` and `/sessions` already follow — and it buys something the other
//! boxes do not have, because in Normal the gesture is free to mean *move the
//! highlighted panel* rather than *dock this box*.
//!
//! The cursor stays on a real panel rather than a filtered position, so
//! typing narrows what is *visible* without renumbering what `Enter` and the
//! digits act on. A user who filtered to `chat` and pressed `Enter` expects
//! chat, not "the third of whatever matched".
//!
//! ## Why the layout is a strip and not rows
//!
//! Which edge the panel lives on and which panel is loaded are two different
//! questions, and the panel list answers only the second. Putting the
//! placements into the same navigable list would renumber every panel and
//! make `Enter` mean something new depending on where the cursor had drifted
//! — so the placements get a display-only strip with one key, leaving the
//! panel cursor and the digits exactly as they were.

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget};
use ratatui::Frame;
use std::sync::Arc;

use crate::app::state::panel_hotkeys::PanelHotkeys;
use crate::app::TuiMsg;
use crate::components::component::{Component, DialogType};
use crate::components::dialogs::panel_list::PanelListState;
use crate::components::hint_line::HintLine;
use crate::components::section::Section;
use crate::input::InputMode;
use crate::panels::{PanelPlacement, SidePanelId};
use crate::theme::Theme;

/// The mode-specific footer, built as one row through the vocabulary.
///
/// The keys that differ between modes are exactly the ones a user reaches for
/// and then finds do nothing, so the row follows the mode rather than naming a
/// union. `Esc` leads because the row is budgeted to the box's inner width and
/// is cut from the end: the key that leaves is the one that must survive the
/// cut. The box's `Esc` is the mode switch, not an exit — the wording says so.
fn footer_line(mode: InputMode, filtering: bool) -> HintLine {
    let mut hint = HintLine::new();
    match (mode, filtering) {
        (InputMode::Insert, true) => {
            hint.push_required("Esc", "normal")
                .push("Enter", "load")
                .push("Bksp", "edit");
        }
        (InputMode::Insert, false) => {
            hint.push_required("Esc", "normal")
                .push("Enter", "load")
                .push("type", "to filter");
        }
        (InputMode::Normal, true) => {
            hint.push_required("Esc", "close")
                .push("Enter", "load")
                .push("⇧H/J/L", "move");
        }
        (InputMode::Normal, false) => {
            hint.push("i", "filter")
                .push("Enter", "load")
                .push("⇧H/J/L", "move");
        }
    }
    hint
}

pub struct PanelManagerDialog {
    theme: Arc<Theme>,
    /// Query, cursor, scroll and mode. Shared with the other panel picker so
    /// `j`/`k`, the filter and the NOR/INS badge cannot mean two different
    /// things in two boxes.
    list: PanelListState,
    /// The user's saved digit bindings, read-only here: saving happens in
    /// the command layer so persistence lives in one place.
    hotkeys: PanelHotkeys,
    /// Which edge the panel is on.
    ///
    /// A copy, not a live borrow: the manager keeps rendering while `p`
    /// rewrites the host underneath it, and a box that had to go back and ask
    /// the app every frame would have to decide what to show in the frame
    /// between the press and the applied change. The command layer is the
    /// only writer, and it owns the truth — this is the box's echo of it.
    placement: PanelPlacement,
    /// Whether `placement` is expanded right now.
    ///
    /// A copy for the same reason `placement` is one: the command layer owns
    /// the truth and this is the box's echo of it. A collapsed column stays
    /// collapsed when the manager opens; the manager must not force-expand an
    /// edge the user deliberately put away.
    placement_visible: bool,
}

impl Clone for PanelManagerDialog {
    fn clone(&self) -> Self {
        Self {
            theme: Arc::clone(&self.theme),
            list: self.list.clone(),
            hotkeys: self.hotkeys.clone(),
            placement: self.placement,
            placement_visible: self.placement_visible,
        }
    }
}

impl std::fmt::Debug for PanelManagerDialog {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("PanelManagerDialog(<filtered panel list>)")
    }
}

impl PanelManagerDialog {
    pub fn new(
        theme: Arc<Theme>,
        hotkeys: PanelHotkeys,
        active: SidePanelId,
        placement: PanelPlacement,
        placement_visible: bool,
    ) -> Self {
        Self {
            theme,
            list: PanelListState::new(active),
            hotkeys,
            placement,
            placement_visible,
        }
    }

    pub fn cursor(&self) -> usize {
        self.list.cursor()
    }

    /// Which mode the filter is in. Exposed for the parity tests, which cannot
    /// see the badge the render draws.
    pub fn input_mode(&self) -> InputMode {
        self.list.mode()
    }

    /// The placement the layout strip is showing.
    pub fn placement(&self) -> PanelPlacement {
        self.placement
    }

    /// Adopt a placement the command layer applied.
    ///
    /// The box has no way to learn this on its own — `TuiMsg` handling runs
    /// outside the mounted component — so the layer pushes it back. Without
    /// this the strip would keep advertising the edge the user just left.
    /// Visibility travels with it for the same reason: a swap can collapse the
    /// edge it leaves, and the strip has to say so.
    pub fn set_placement(&mut self, placement: PanelPlacement, visible: bool) {
        self.placement = placement;
        self.placement_visible = visible;
    }

    /// The highlighted panel.
    pub fn selected(&self) -> Option<SidePanelId> {
        self.list.selected()
    }

    /// True when `panel` passes the current filter.
    ///
    /// Delegated so the manager and the picker can never disagree about what
    /// the filter means.
    pub fn matches(&self, panel: SidePanelId) -> bool {
        self.list.matches(panel)
    }

    /// The live filter text.
    pub fn query(&self) -> &str {
        self.list.query()
    }

    /// The layout strip: every edge, with the live one marked.
    ///
    /// All three are drawn rather than only the current one. `p` cycles, and
    /// a strip showing a single word makes a cycling key read as a glitch —
    /// the user has to see that there are three places to be before "press
    /// `p` again" is a predictable act.
    ///
    /// Kept short because it shares the title row: the box is only about 44
    /// columns wide, and anything longer wraps into the border and loses the
    /// entry at the end — which is the one the user has not tried yet.
    fn layout_spans<'s>(&self, theme: &Arc<Theme>) -> Vec<Span<'s>> {
        let mut spans = vec![Span::styled("  ", Style::default())];
        for placement in PanelPlacement::ALL.iter().copied() {
            let live = placement == self.placement;
            // The bracketed edge says whether it is up. Only the live one does:
            // three states in a 44-column box would wrap, and a wrapped strip
            // loses the entry the user has not tried yet.
            let text = if live {
                if self.placement_visible {
                    format!("[{}]", placement.label())
                } else {
                    format!("[{} collapsed]", placement.label())
                }
            } else {
                placement.label().to_string()
            };
            spans.push(Span::styled(
                format!("{text} "),
                if live {
                    Style::default()
                        .fg(theme.primary)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme.muted)
                },
            ));
        }
        spans.push(Span::styled("· p", Style::default().fg(theme.muted)));
        let shown = self.list.shown().len();
        let total = SidePanelId::ALL.len();
        spans.push(Span::styled(
            if self.list.shows_all() {
                format!(" · A full ({total})")
            } else {
                format!(" · A all ({shown}/{total})")
            },
            Style::default().fg(theme.muted),
        ));
        spans
    }
}

impl Component for PanelManagerDialog {
    fn dialog_esc_disposition(&self) -> crate::components::component::DialogEscDisposition {
        if self.list.mode() == crate::input::InputMode::Insert {
            crate::components::component::DialogEscDisposition::PreserveInsert
        } else {
            crate::components::component::DialogEscDisposition::CloseInNormal
        }
    }
    fn handle_key(&mut self, key: crossterm::event::KeyEvent) -> Option<TuiMsg> {
        use crossterm::event::{KeyCode, KeyModifiers};

        // The directional is a Normal-mode verb only. In Insert `Shift+H` is
        // the letter `H` and has to reach the filter — checked ahead of the
        // match so the printable arm below cannot shadow it with a bare `H`.
        //
        // `named_by` returns `None` for an upward direction because
        // `PanelPlacement` has no top edge, so `Shift+K` and `Shift+↑` yield
        // nothing on every press. That is why the footer names `⇧H/J/L` and
        // not `⇧H/J/K/L`: a verb cannot be implemented without a new placement,
        // which is a capability decision this surface does not take. The
        // no-op is deliberate and asserted by `an_upward_directional_moves_nothing`.
        if self.list.mode() == InputMode::Normal {
            if let Some(dir) = crate::panels::direction_of(key) {
                let panel = self.selected()?;
                return Some(TuiMsg::MovePanelTo {
                    panel,
                    placement: crate::panels::PanelPlacement::named_by(dir)?,
                });
            }
        }

        // The manager's own verbs are answered first; everything shared with the
        // other panel picker (Esc, arrows, `j`/`k`, `i`/`a`, Insert text) is
        // delegated so the two boxes cannot drift.
        match key.code {
            // Loading is the primary act in both modes: a user who filtered to
            // `chat` and pressed Enter wants chat, not to be handed back to a
            // box they have to leave themselves.
            KeyCode::Enter => {
                let panel = self.selected()?;
                return Some(TuiMsg::SelectPanel { panel });
            }
            // The layout strip. Not a filter character and not a panel verb:
            // `p` answers "where does the panel live", which the panel list
            // cannot, and folding it into the list would renumber every
            // panel. Guarded on no modifier for the same reason the digits
            // are — a `Ctrl+P` must keep its own meaning.
            KeyCode::Char('p')
                if self.list.mode() == InputMode::Normal && key.modifiers == KeyModifiers::NONE =>
            {
                return Some(TuiMsg::CyclePanelPlacement);
            }
            KeyCode::Char('A')
                if self.list.mode() == InputMode::Normal
                    && (key.modifiers.contains(KeyModifiers::SHIFT)
                        || key.modifiers.is_empty()) =>
            {
                self.list.toggle_show_all();
                return None;
            }
            // A digit binds the *highlighted* panel. Guarded on no modifier
            // so a Ctrl+digit (which recalls a saved panel) is not swallowed
            // here and recorded as a fresh binding by accident.
            KeyCode::Char(d)
                if self.list.mode() == InputMode::Normal
                    && key.modifiers == KeyModifiers::NONE
                    && d.is_ascii_digit() =>
            {
                let panel = self.selected()?;
                return Some(TuiMsg::SavePanelHotkey { digit: d, panel });
            }
            _ => {}
        }
        self.list.handle_shared_key(key)
    }

    fn update(&mut self, _msg: TuiMsg) -> Option<TuiMsg> {
        // Purely local state: every change is the user's own key, so there is
        // nothing for a pushed message to carry.
        None
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let buf = frame.buffer_mut();
        let height = area.height;
        // The verbs ride the list box's bottom edge, so they cost no row and
        // no longer trade against the filter block: below 13 rows the filter
        // still moves into the title strip, but the hint survives either way.
        let filter_rows = if height >= 13 { 3 } else { 0 };
        let chunks = Layout::vertical([
            Constraint::Length(3),           // title (+ the strip on its inner row)
            Constraint::Length(filter_rows), // filter
            Constraint::Min(1),              // list, whose edge carries the verbs
        ])
        .split(area);

        let title_inner = Section::new("Panels", theme)
            .focused(true)
            .draw(chunks[0], buf);

        // The strip shares the title's inner row rather than taking a chunk
        // of its own. A dedicated 3-row block looks right at 40 rows tall and
        // then, at 24, the fixed chunks exceed the box and the *footer* — the
        // one place the keys are written down — is pushed off the bottom
        // entirely. One row inside a block that already exists cannot cost
        // the footer anything.
        let strip = Rect {
            height: 1,
            ..title_inner
        };
        let filtering = self.list.filtering();
        // With no filter block the strip carries the query instead.
        let strip_spans = if filter_rows == 0 && filtering {
            self.list.filter_row(theme, "panels")
        } else {
            self.layout_spans(theme)
        };
        Widget::render(Paragraph::new(Line::from(strip_spans)), strip, buf);

        if filter_rows > 0 {
            // The edge is primary exactly while it holds the filter.
            let filter_inner = Section::plain(theme)
                .focused(filtering)
                .draw(chunks[1], buf);
            Widget::render(
                Paragraph::new(Line::from(self.list.filter_row(theme, "panels"))),
                filter_inner,
                buf,
            );
        }

        // The list. A filtered-out row stays visible but dimmed rather than
        // disappearing: the user needs to see *why* the entry they expected
        // is not there.
        let mut lines: Vec<Line<'static>> = Vec::new();
        for index in self.list.shown() {
            let Some(panel) = SidePanelId::ALL.get(index).copied() else {
                continue;
            };
            let selected = index == self.list.effective_cursor();
            let visible = self.list.matches(panel);
            let saved = self.hotkeys.digit_for(panel);
            let badge = match saved {
                Some(digit) => format!("  ^-{digit}"),
                None => String::new(),
            };
            let parent = match panel.parent() {
                Some(parent) => format!("  → {}", parent.label()),
                None => String::new(),
            };
            let marker = if selected { "▸" } else { " " };
            let style = self.list.row_style(theme, index, visible);
            lines.push(Line::from(vec![
                Span::styled(format!("{marker} "), style),
                Span::styled(format!("{:<10}", panel.label()), style),
                Span::styled(
                    format!("{}  ", panel.hint()),
                    Style::default().fg(theme.muted),
                ),
                Span::styled(parent, Style::default().fg(theme.muted)),
                Span::styled(badge, Style::default().fg(theme.warning)),
            ]));
        }
        // Mode-specific: the keys that differ are the ones a user reaches for.
        // The edge's real width is the budget, so `fit_parts` drops whole
        // verbs rather than clipping one mid-key. `p` and the digits are not
        // repeated — the strip and the rows name them.
        let footer = footer_line(self.list.mode(), filtering);
        let budget = usize::from(chunks[2].width.saturating_sub(4)).max(1);
        let list_inner = Section::plain(theme)
            .hint(&footer.render(budget))
            .draw(chunks[2], buf);
        let list_box_height = chunks[2].height;
        Widget::render(
            Paragraph::new(lines).scroll((self.list.scroll(list_box_height), 0)),
            list_inner,
            buf,
        );
    }

    fn dialog_type(&self) -> DialogType {
        DialogType::PanelManager
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::PanelClass;
    use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};

    fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent {
            code,
            modifiers,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        }
    }

    fn dialog() -> PanelManagerDialog {
        PanelManagerDialog::new(
            Arc::new(Theme::default()),
            PanelHotkeys::default(),
            SidePanelId::Session,
            PanelPlacement::Right,
            true,
        )
    }

    #[test]
    fn the_list_shows_the_full_panels_and_folds_the_detail_views() {
        let d = dialog();
        let shown: Vec<SidePanelId> = d
            .list
            .shown()
            .into_iter()
            .filter_map(|index| SidePanelId::ALL.get(index).copied())
            .collect();
        assert!(shown.contains(&SidePanelId::Chat));
        assert!(shown.contains(&SidePanelId::Files));
        assert!(
            shown.contains(&SidePanelId::Repos),
            "Repos is a full panel and belongs in the /panels list"
        );
        assert!(
            !shown.contains(&SidePanelId::Diff),
            "a diff view belongs to Review and is not a top-level panel"
        );
        assert!(
            shown.len() < SidePanelId::ALL.len(),
            "the list has to be shorter than the registry or nothing was folded"
        );
        assert!(
            shown.iter().all(|panel| panel.class() == PanelClass::Full),
            "only full panels are listed by default"
        );
    }

    #[test]
    fn shift_a_shows_and_hides_the_folded_views() {
        let mut d = dialog();
        assert_eq!(
            d.handle_key(key(KeyCode::Char('A'), KeyModifiers::SHIFT)),
            None
        );
        assert!(d.list.shows_all());
        assert_eq!(d.list.shown().len(), SidePanelId::ALL.len());
        d.handle_key(key(KeyCode::Char('A'), KeyModifiers::SHIFT));
        assert!(!d.list.shows_all());
        assert!(d.list.shown().len() < SidePanelId::ALL.len());
    }

    #[test]
    fn a_filter_reveals_a_folded_panel_by_name() {
        let mut d = dialog();
        d.handle_key(key(KeyCode::Char('i'), KeyModifiers::NONE));
        for ch in "diff".chars() {
            d.handle_key(key(KeyCode::Char(ch), KeyModifiers::NONE));
        }
        assert!(
            d.list.appears(SidePanelId::Diff.index()),
            "a user who types `diff` means the diff view"
        );
    }

    #[test]
    fn stepping_the_list_skips_folded_rows() {
        let mut d = dialog();
        // Session → Chat → Terminal → Workspace → Help → Sessions;
        // `Tree` is folded.
        for _ in 0..5 {
            d.handle_key(key(KeyCode::Down, KeyModifiers::NONE));
        }
        assert_eq!(d.selected(), Some(SidePanelId::Sessions));
    }

    #[test]
    fn opens_on_the_live_panel_so_enter_is_a_no_op() {
        let d = PanelManagerDialog::new(
            Arc::new(Theme::default()),
            PanelHotkeys::default(),
            SidePanelId::Terminal,
            PanelPlacement::Right,
            true,
        );
        assert_eq!(d.selected(), Some(SidePanelId::Terminal));
    }

    /// The footer is the only place the directional is written down, so it must
    /// name the edges that exist. `Shift+K` has no top edge to move a panel to
    /// (`PanelPlacement::named_by(Up)` is `None`), so advertising it is the
    /// defect `an_upward_directional_moves_nothing` documents from the other
    /// side.
    #[test]
    fn the_normal_footer_names_only_the_edges_that_exist() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let theme = Arc::new(Theme::default());
        let mut d = dialog();
        let mut terminal = Terminal::new(TestBackend::new(60, 24)).expect("test terminal");
        terminal
            .draw(|frame| d.render(frame, frame.area(), &theme))
            .expect("draw the panel manager");
        let text: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(
            text.contains("⇧H/J/L move"),
            "the footer stopped naming the live edges: {text}"
        );
        assert!(
            !text.contains("⇧H/J/K/L"),
            "the footer names an edge that does not exist: {text}"
        );
    }
    #[test]
    fn a_short_box_still_renders_the_panel_list() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let theme = Arc::new(Theme::default());
        for (width, height) in [(48u16, 16u16), (48, 12), (48, 8)] {
            let mut d = dialog();
            let mut terminal =
                Terminal::new(TestBackend::new(width, height)).expect("test terminal");
            terminal
                .draw(|frame| d.render(frame, frame.area(), &theme))
                .expect("draw the panel manager");
            let text: String = terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|cell| cell.symbol())
                .collect();
            assert!(
                text.contains("Session"),
                "the {width}x{height} box clipped its list: {text}"
            );
            if height >= 9 {
                assert!(
                    text.contains("Enter load"),
                    "the {width}x{height} box lost its keys: {text}"
                );
            }
            assert!(
                text.starts_with('┌'),
                "the {width}x{height} box painted outside its area"
            );
        }
    }

    #[test]
    fn enter_selects_the_highlighted_panel() {
        let mut d = dialog();
        d.handle_key(key(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(
            d.handle_key(key(KeyCode::Enter, KeyModifiers::NONE)),
            Some(TuiMsg::SelectPanel {
                panel: SidePanelId::Chat
            })
        );
    }

    #[test]
    fn the_highlight_is_clamped_rather_than_wrapping() {
        let mut d = dialog(); // opens at index 0
        for _ in 0..10 {
            d.handle_key(key(KeyCode::Up, KeyModifiers::NONE));
        }
        assert_eq!(d.cursor(), 0, "must not wrap past the first panel");
    }

    /// Filtering is an Insert-mode act. Opening in Normal is what makes the
    /// box readable on arrival: `j`/`k` walk the highlight instead of silently
    /// typing letters nobody can see.
    #[test]
    fn the_box_opens_in_normal_so_the_list_is_readable_first() {
        let d = dialog();
        assert_eq!(d.input_mode(), InputMode::Normal);
    }

    #[test]
    fn typing_narrows_what_is_visible_without_moving_the_highlight() {
        let mut d = dialog();
        d.handle_key(key(KeyCode::Down, KeyModifiers::NONE)); // highlight Chat
        d.handle_key(key(KeyCode::Char('i'), KeyModifiers::NONE)); // to the filter
        for ch in "term".chars() {
            d.handle_key(key(KeyCode::Char(ch), KeyModifiers::NONE));
        }
        // Terminal does not match "term"? It does. Chat is filtered out but
        // the highlight is still where it was.
        assert!(!d.matches(SidePanelId::Chat));
        assert!(d.matches(SidePanelId::Terminal));
        assert_eq!(d.cursor(), 1, "filtering must not renumber the cursor");
    }

    /// In Normal a printable is a verb, not text. Without this the box would
    /// swallow every letter the user typed at it.
    #[test]
    fn a_printable_in_normal_is_not_a_filter_character() {
        let mut d = dialog();
        d.handle_key(key(KeyCode::Char('x'), KeyModifiers::NONE));
        d.handle_key(key(KeyCode::Char('y'), KeyModifiers::NONE));
        assert_eq!(d.query(), "", "Normal-mode keys must not narrow the list");
    }

    #[test]
    fn a_digit_binds_the_highlighted_panel() {
        let mut d = dialog();
        d.handle_key(key(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(
            d.handle_key(key(KeyCode::Char('1'), KeyModifiers::NONE)),
            Some(TuiMsg::SavePanelHotkey {
                digit: '1',
                panel: SidePanelId::Chat
            })
        );
    }

    /// Esc leaves Insert with the query intact; one Normal-mode press closes.
    #[test]
    fn escape_leaves_insert_then_closes_without_clearing_the_query() {
        let mut d = dialog();
        d.handle_key(key(KeyCode::Char('i'), KeyModifiers::NONE));
        d.handle_key(key(KeyCode::Char('c'), KeyModifiers::NONE));

        assert_eq!(
            d.handle_key(key(KeyCode::Esc, KeyModifiers::NONE)),
            None,
            "Esc leaves Insert without closing"
        );
        assert_eq!(d.input_mode(), InputMode::Normal);
        assert_eq!(d.query(), "c", "the query survives Esc");
        assert_eq!(
            d.handle_key(key(KeyCode::Esc, KeyModifiers::NONE)),
            Some(TuiMsg::CloseDialog),
            "one Normal-mode Esc closes even with a query"
        );
        assert_eq!(d.query(), "c", "the query is not cleared first");
    }

    /// The reason the box needs a mode of its own: in Normal the gesture is
    /// free, so it means "put this panel over there" — the same gesture the
    /// main buffer uses, not a manager-only verb with its own vocabulary.
    #[test]
    fn the_normal_directional_moves_the_highlighted_panel() {
        let mut d = dialog();
        assert_eq!(
            d.handle_key(key(KeyCode::Char('H'), KeyModifiers::SHIFT)),
            Some(TuiMsg::MovePanelTo {
                panel: SidePanelId::Session,
                placement: PanelPlacement::Left,
            })
        );
        assert_eq!(
            d.handle_key(key(KeyCode::Char('L'), KeyModifiers::SHIFT)),
            Some(TuiMsg::MovePanelTo {
                panel: SidePanelId::Session,
                placement: PanelPlacement::Right,
            })
        );
        // The arrow twin resolves identically, for terminals that disagree
        // about how a shifted letter arrives.
        assert_eq!(
            d.handle_key(key(KeyCode::Left, KeyModifiers::SHIFT)),
            Some(TuiMsg::MovePanelTo {
                panel: SidePanelId::Session,
                placement: PanelPlacement::Left,
            })
        );
    }

    /// `Shift+K` names no edge — there is no top — so it must do nothing at
    /// all rather than inventing a destination.
    #[test]
    fn an_upward_directional_moves_nothing() {
        let mut d = dialog();
        assert_eq!(
            d.handle_key(key(KeyCode::Char('K'), KeyModifiers::SHIFT)),
            None
        );
    }

    /// The guard that makes the split necessary: in Insert, `Shift+H` is the
    /// letter `H` and has to reach the filter.
    #[test]
    fn the_directional_is_a_filter_character_in_insert() {
        let mut d = dialog();
        d.handle_key(key(KeyCode::Char('i'), KeyModifiers::NONE));
        d.handle_key(key(KeyCode::Char('H'), KeyModifiers::SHIFT));
        assert_eq!(d.input_mode(), InputMode::Insert);
        assert_eq!(d.query(), "H", "the H reached the filter");
    }

    /// A bare arrow is not the gesture. In the manager it walks the highlight
    /// in either mode, because it is never a letter.
    #[test]
    fn a_bare_arrow_walks_the_list_in_insert() {
        let mut d = dialog();
        d.handle_key(key(KeyCode::Char('i'), KeyModifiers::NONE));
        d.handle_key(key(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(d.cursor(), 1);
        assert_eq!(d.query(), "", "and did not filter anything");
    }

    // --------------------------------------------------------------- layout

    /// `p` asks where the panel lives, which the panel list cannot answer.
    /// It must not also be a filter character, or the layout would be
    /// unreachable while the user is searching for a panel.
    #[test]
    fn p_asks_for_the_layout_rather_than_filtering() {
        let mut d = dialog();
        assert_eq!(
            d.handle_key(key(KeyCode::Char('p'), KeyModifiers::NONE)),
            Some(TuiMsg::CyclePanelPlacement)
        );
    }

    /// A `Ctrl+P` is a different gesture that something else may own.
    #[test]
    fn a_modified_p_is_not_the_layout_key() {
        let mut d = dialog();
        // Unmodified handling falls through to the filter branch below.
        assert_ne!(
            d.handle_key(key(KeyCode::Char('P'), KeyModifiers::CONTROL)),
            Some(TuiMsg::CyclePanelPlacement)
        );
    }

    /// Cycling the layout must not move the panel highlight: the two answer
    /// different questions, and folding them together would renumber every
    /// panel row for a change that touches none of them.
    #[test]
    fn the_layout_is_independent_of_the_panel_cursor() {
        let mut d = dialog();
        d.handle_key(key(KeyCode::Down, KeyModifiers::NONE));
        let cursor = d.cursor();
        d.handle_key(key(KeyCode::Char('p'), KeyModifiers::NONE));
        assert_eq!(d.cursor(), cursor);
    }

    /// The strip has to be able to describe an applied change it did not
    /// make itself — `TuiMsg` handling runs outside the mounted box.
    #[test]
    fn the_box_adopts_the_placement_the_command_layer_applied() {
        let mut d = dialog();
        assert_eq!(d.placement(), PanelPlacement::Right);
        d.set_placement(PanelPlacement::Bottom, true);
        assert_eq!(d.placement(), PanelPlacement::Bottom);
    }

    /// All three edges are drawn, with the live one marked. A strip showing
    /// one word makes a cycling key read as a glitch.
    #[test]
    fn the_layout_strip_names_every_placement() {
        let theme = Arc::new(Theme::default());
        let d = dialog();
        let text: String = d
            .layout_spans(&theme)
            .iter()
            .map(|s| s.content.as_ref())
            .collect();
        for placement in PanelPlacement::ALL {
            assert!(
                text.contains(placement.label()),
                "{placement:?} is missing from the strip: {text}"
            );
        }
        assert!(
            text.contains("[Right]"),
            "the live placement must be marked: {text}"
        );
    }

    #[test]
    fn the_strip_moves_its_mark_with_the_placement() {
        let theme = Arc::new(Theme::default());
        let mut d = dialog();
        d.set_placement(PanelPlacement::Left, true);
        let text: String = d
            .layout_spans(&theme)
            .iter()
            .map(|s| s.content.as_ref())
            .collect();
        assert!(text.contains("[Left]"), "{text}");
        assert!(!text.contains("[Right]"), "{text}");
    }
}
#[cfg(test)]
mod dialog_frame {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    use crate::app::state::panel_hotkeys::PanelHotkeys;

    /// The box's own rows, painted into exactly the rect the host places it in.
    fn rows(dialog: &mut PanelManagerDialog, rect: Rect, theme: &Arc<Theme>) -> Vec<String> {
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
    fn the_panel_manager_verbs_ride_the_list_boxs_bottom_edge() {
        let theme = Arc::new(Theme::dark());
        let mut dialog = PanelManagerDialog::new(
            Arc::clone(&theme),
            PanelHotkeys::default(),
            SidePanelId::ALL[0],
            PanelPlacement::Right,
            true,
        );
        let screen = Rect::new(0, 0, 120, 40);
        let rect =
            crate::components::dialog_size::clamp_area(dialog.preferred_area(screen), screen);
        let rows = rows(&mut dialog, rect, &theme);

        let last = rows.last().expect("the box paints at least one row");
        assert!(
            last.contains("Enter load"),
            "the panel manager's verbs must be on the bottom edge: {last:?}"
        );
        assert!(
            last.starts_with('└') && last.ends_with('┘'),
            "the hint row must be the list box's bottom edge: {last:?}"
        );
        assert!(
            rows[..rows.len() - 1]
                .iter()
                .all(|row| !row.contains("Enter load")),
            "a body row still carries the verbs: {rows:#?}"
        );
    }
}
