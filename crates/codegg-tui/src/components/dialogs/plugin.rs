use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;
use std::sync::Arc;

use crate::app::TuiMsg;
use crate::components::component::{Component, DialogType};
use crate::components::hint_line::HintLine;
use crate::components::section::{Section, SectionFrame};
use crate::theme::Theme;

/// The verbs this box dispatches, for the panel host to reuse verbatim.
///
/// `handle_key` also answers `↑/↓` and `Esc`, and neither belongs in a hosted
/// hint: `SidePanelHost::handle_key` claims the arrows as panel directions
/// before consulting the widget, and `Esc` is the mode switch — it means
/// "close" in the modal box and something else in a column. So the old
/// `" j/k scroll | Esc close "` footer advertised a pair a focused column
/// cannot deliver. The verbs moved to `keymap_hint`; see
/// [`PluginDialog::render_body`] for why the scroll indicator did not.
fn hint() -> HintLine {
    let mut hint = HintLine::new();
    hint.push("j/k", "scroll");
    hint
}

#[derive(Clone)]
pub struct PluginDialog {
    id: String,
    title: String,
    lines: Vec<String>,
    scroll: usize,
}

impl PluginDialog {
    pub fn new(id: String, title: String, lines: Vec<String>) -> Self {
        Self {
            id,
            title,
            lines,
            scroll: 0,
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn update_content(&mut self, lines: Vec<String>) {
        self.lines = lines;
        self.scroll = 0;
    }

    pub fn set_title(&mut self, title: String) {
        self.title = title;
    }

    /// One body routine for both render paths.
    ///
    /// The modal's verbs ride the content box's bottom edge, and the same edge
    /// also carries the scroll position — a value, not a verb, and the only
    /// end-of-content signal on screen. `j`/`k` are deliberately unbounded
    /// against the rect (`handle_key` caps at `lines.len() - 1`, which has
    /// nothing to do with how many rows the column has), so the value is drawn
    /// on a reserved bottom row in the hosted path too, on its own.
    fn render_body(&self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>, chrome: SectionFrame) {
        let (content_area, status_area) = match chrome {
            SectionFrame::Owned => {
                // Two boxes, not three: the content box reaches the dialog's
                // bottom edge and carries the verbs on that edge, so the footer
                // box that existed only to hold one hint row is gone. The
                // content rect is read before the hint is built, because the
                // scroll position painted there depends on it.
                let chunks =
                    Layout::vertical([Constraint::Length(3), Constraint::Min(1)]).split(area);

                // The caller supplies this title (a plugin's display name), so
                // it is data and keeps its own casing.
                Section::verbatim(&self.title, theme)
                    .focused(true)
                    .draw(chunks[0], frame.buffer_mut());
                let content = Section::plain(theme).inner(chunks[1]);
                (content, Some(chunks[1]))
            }
            SectionFrame::Hosted => {
                // One row is held back for the scroll indicator, and only when
                // there is room for content as well. Reserving it
                // unconditionally would make the viewport depend on its own
                // output; `area` is already inset by the host's border.
                if area.height >= 2 {
                    let content = Rect {
                        height: area.height - 1,
                        ..area
                    };
                    let status = Rect {
                        y: area.y.saturating_add(content.height),
                        height: 1,
                        ..area
                    };
                    (content, Some(status))
                } else {
                    (area, None)
                }
            }
        };

        // The content area is already the rect inside the section's edge on
        // both paths, so the viewport is the same measurement for each.
        let visible_lines = content_area.height as usize;
        let total_lines = self.lines.len();
        let max_scroll = total_lines.saturating_sub(visible_lines);

        let start_idx = self.scroll.min(max_scroll);
        let end_idx = (start_idx + visible_lines).min(total_lines);

        let display_lines: Vec<Line> = self.lines[start_idx..end_idx]
            .iter()
            .map(|s| {
                Line::from(Span::styled(
                    s.as_str(),
                    Style::default().fg(theme.foreground),
                ))
            })
            .collect();

        let content_para = Paragraph::new(display_lines).wrap(Wrap { trim: false });

        let scroll_indicator = if total_lines > visible_lines {
            format!(" {}-{} of {} ", start_idx + 1, end_idx, total_lines)
        } else {
            String::new()
        };

        match chrome {
            SectionFrame::Owned => {
                let mut hint = HintLine::new();
                hint.push_required("Esc", "close").push("j/k", "scroll");
                if !scroll_indicator.is_empty() {
                    hint.push(scroll_indicator.trim(), "");
                }
                let edge = status_area.expect("the modal layout always has a content edge");
                // The edge's real width is the budget: a row rendered unbounded
                // is clipped mid-item by the frame instead, which can leave a
                // verb spelled as a fragment of a key.
                let budget = usize::from(edge.width.saturating_sub(4)).max(1);
                let hint_text = hint.render(budget);
                Section::plain(theme)
                    .hint(&hint_text)
                    .draw(edge, frame.buffer_mut());
                frame.render_widget(content_para, content_area);
            }
            SectionFrame::Hosted => {
                frame.render_widget(content_para, content_area);
                // The indicator outlives the footer it used to be half-buried
                // in, because it is content rather than a verb — and it is
                // the only end-of-content signal on screen.
                if let (Some(status_area), false) = (status_area, scroll_indicator.is_empty()) {
                    let indicator = Paragraph::new(Line::from(Span::styled(
                        scroll_indicator,
                        Style::default().fg(theme.secondary),
                    )));
                    frame.render_widget(indicator, status_area);
                }
            }
        }
    }
}

impl Component for PluginDialog {
    fn dialog_esc_disposition(&self) -> crate::components::component::DialogEscDisposition {
        crate::components::component::DialogEscDisposition::CloseInNormal
    }
    /// A plain viewer box: no composer, no live filter, no mode of its own,
    /// so the panel host may resolve `Shift+←/→/↑/↓` as the docking gesture
    /// before this dialog sees the key.
    fn docks_as_viewer(&self) -> bool {
        {
            true
        }
    }
    fn dialog_type(&self) -> DialogType {
        DialogType::Plugin
    }

    fn handle_key(&mut self, key: crossterm::event::KeyEvent) -> Option<TuiMsg> {
        match key.code {
            crossterm::event::KeyCode::Up | crossterm::event::KeyCode::Char('k') => {
                self.scroll = self.scroll.saturating_sub(1);
                None
            }
            crossterm::event::KeyCode::Down | crossterm::event::KeyCode::Char('j') => {
                let max_scroll = self.lines.len().saturating_sub(1);
                if self.scroll < max_scroll {
                    self.scroll += 1;
                }
                None
            }
            crossterm::event::KeyCode::Esc => Some(TuiMsg::CloseDialog),
            _ => None,
        }
    }

    fn update(&mut self, _msg: TuiMsg) -> Option<TuiMsg> {
        None
    }

    /// The verbs this box owns, spelled the way this box spells them.
    ///
    /// Deliberately shorter than the footer it replaces: see [`hint`].
    fn keymap_hint_line(&self) -> Option<HintLine> {
        Some(hint())
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        self.render_body(frame, area, theme, SectionFrame::Owned);
    }

    /// The content alone, inside the frame the host already drew.
    ///
    /// `Component::render` stacked three bordered chunks over the host's
    /// border, its title and the `●` focus marker — overwriting all three,
    /// which is why a focused column and an unfocused one looked the same.
    /// What is left here is the *same* routine the modal path uses, not a
    /// second implementation: see [`PluginDialog::render_body`] for why one
    /// scroll window cannot be computed twice.
    fn render_in_panel(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let inner = Section::plain(theme)
            .frame(SectionFrame::Hosted)
            .draw(area, frame.buffer_mut());
        if inner.height == 0 || inner.width == 0 {
            return;
        }
        self.render_body(frame, inner, theme, SectionFrame::Hosted);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_new_plugin_dialog() {
        let dialog = PluginDialog::new("test-id".into(), "Test Plugin".into(), vec![]);
        assert_eq!(dialog.id(), "test-id");
        assert_eq!(dialog.title, "Test Plugin");
    }

    #[test]
    fn test_scroll_down() {
        let lines: Vec<String> = (0..20).map(|i| format!("line {}", i)).collect();
        let mut dialog = PluginDialog::new("id".into(), "Title".into(), lines);

        assert_eq!(dialog.scroll, 0);
        dialog.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Down,
            crossterm::event::KeyModifiers::empty(),
        ));
        assert_eq!(dialog.scroll, 1);
    }

    #[test]
    fn test_scroll_up() {
        let lines: Vec<String> = (0..20).map(|i| format!("line {}", i)).collect();
        let mut dialog = PluginDialog::new("id".into(), "Title".into(), lines);

        dialog.scroll = 5;
        dialog.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Up,
            crossterm::event::KeyModifiers::empty(),
        ));
        assert_eq!(dialog.scroll, 4);
    }

    #[test]
    fn test_scroll_up_at_zero_stays_at_zero() {
        let lines: Vec<String> = (0..20).map(|i| format!("line {}", i)).collect();
        let mut dialog = PluginDialog::new("id".into(), "Title".into(), lines);

        assert_eq!(dialog.scroll, 0);
        dialog.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Up,
            crossterm::event::KeyModifiers::empty(),
        ));
        assert_eq!(dialog.scroll, 0);
    }

    #[test]
    fn test_scroll_down_capped() {
        let lines: Vec<String> = (0..3).map(|i| format!("line {}", i)).collect();
        let mut dialog = PluginDialog::new("id".into(), "Title".into(), lines);

        // scroll past the end
        dialog.scroll = 2;
        dialog.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Down,
            crossterm::event::KeyModifiers::empty(),
        ));
        assert_eq!(dialog.scroll, 2);
    }

    #[test]
    fn test_vim_keys() {
        let lines: Vec<String> = (0..20).map(|i| format!("line {}", i)).collect();
        let mut dialog = PluginDialog::new("id".into(), "Title".into(), lines);

        dialog.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('j'),
            crossterm::event::KeyModifiers::empty(),
        ));
        assert_eq!(dialog.scroll, 1);

        dialog.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('k'),
            crossterm::event::KeyModifiers::empty(),
        ));
        assert_eq!(dialog.scroll, 0);
    }

    #[test]
    fn test_esc_closes_dialog() {
        let mut dialog = PluginDialog::new("id".into(), "Title".into(), vec![]);

        let msg = dialog.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Esc,
            crossterm::event::KeyModifiers::empty(),
        ));
        assert_eq!(msg, Some(TuiMsg::CloseDialog));
    }

    #[test]
    fn test_update_content_replaces_lines_and_resets_scroll() {
        let initial_lines: Vec<String> = (0..20).map(|i| format!("line {}", i)).collect();
        let mut dialog = PluginDialog::new("id".into(), "Title".into(), initial_lines);

        dialog.scroll = 10;
        let new_lines: Vec<String> = (0..5).map(|i| format!("new {}", i)).collect();
        dialog.update_content(new_lines);

        assert_eq!(dialog.lines.len(), 5);
        assert_eq!(dialog.lines[0], "new 0");
        assert_eq!(dialog.scroll, 0);
    }

    #[test]
    fn test_dialog_type() {
        let dialog = PluginDialog::new("id".into(), "Title".into(), vec![]);
        assert_eq!(dialog.dialog_type(), DialogType::Plugin);
    }

    fn rendered_rows(dialog: &PluginDialog, width: u16, height: u16) -> Vec<String> {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let theme = Arc::new(Theme::dark());
        let mut dialog = dialog.clone();
        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test terminal");
        terminal
            .draw(|frame| dialog.render(frame, frame.area(), &theme))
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

    #[test]
    fn the_verbs_ride_the_content_boxes_bottom_edge() {
        let lines: Vec<String> = (1..=60).map(|n| format!("line {n:02}")).collect();
        let dialog = PluginDialog::new("id".into(), " Plugin ".into(), lines);

        for (width, height, content_rows) in [(100u16, 30u16, 25usize), (60, 15, 10)] {
            let rows = rendered_rows(&dialog, width, height);
            let last = rows
                .last()
                .unwrap_or_else(|| panic!("the box paints no row at {width}x{height}"));
            assert!(
                last.contains("Esc close · j/k scroll"),
                "the verbs must ride the bottom edge at {width}x{height}, got {last:?}"
            );
            assert!(
                last.starts_with('└') && last.ends_with('┘'),
                "the hint row must be the content box's bottom edge at {width}x{height}: {last:?}"
            );
            assert!(
                rows[..rows.len() - 1]
                    .iter()
                    .all(|row| !row.contains("Esc close")),
                "a body row still carries the verbs at {width}x{height}:\n{}",
                rows.join("\n")
            );
            assert_eq!(
                rows.iter().filter(|row| row.contains("line ")).count(),
                content_rows,
                "the content box owns every row between the title and its bottom edge at {width}x{height}"
            );
        }
    }

    #[test]
    fn the_minimum_size_keeps_the_verbs_on_the_edge() {
        let lines: Vec<String> = (1..=60).map(|n| format!("line {n:02}")).collect();
        let dialog = PluginDialog::new("id".into(), " Plugin ".into(), lines);
        let rows = rendered_rows(&dialog, 20, 6);
        let last = rows.last().expect("the box paints at least one row");
        assert!(
            last.contains("Esc close"),
            "the verbs must survive the minimum size: {last:?}"
        );
        assert!(
            rows.join("\n").contains("Plugin"),
            "the title must survive the minimum size:\n{}",
            rows.join("\n")
        );
    }
}
