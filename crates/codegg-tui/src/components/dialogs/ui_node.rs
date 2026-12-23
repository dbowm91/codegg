use std::sync::Arc;

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget, Wrap};
use ratatui::Frame;

use codegg_protocol::ui::UiNode;

use crate::app::TuiMsg;
use crate::components::component::{Component, DialogType};
use crate::components::hint_line::HintLine;
use crate::components::section::Section;
use crate::components::ui_node_renderer::UiNodeRenderer;
use crate::theme::Theme;

/// The keys this box dispatches, and the row position its bottom edge reports.
///
/// The exit leads because the edge drops whole items from its tail: a row that
/// loses the key that leaves is the one loss a hint cannot afford. The
/// position rides last for the same reason — it is a value, and a value may
/// go before a verb does.
fn footer_hint(indicator: &str) -> HintLine {
    let mut hint = HintLine::new();
    hint.push_required("Esc/Enter", "close")
        .push("j/k", "scroll")
        .push("PageUp/PageDown", "page")
        .push("Home/End", "jump");
    if !indicator.is_empty() {
        hint.push(indicator, "");
    }
    hint
}

#[derive(Clone)]
pub struct UiNodeDialog {
    id: String,
    title: String,
    body: UiNode,
    scroll: usize,
}

impl UiNodeDialog {
    pub fn new(id: String, title: String, body: UiNode) -> Self {
        Self {
            id,
            title,
            body,
            scroll: 0,
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn update_content(&mut self, body: UiNode) {
        self.body = body;
        self.scroll = 0;
    }

    pub fn set_title(&mut self, title: String) {
        self.title = title;
    }

    pub fn lines(&self) -> Vec<String> {
        UiNodeRenderer::node_to_lines(&self.body)
    }
}

impl Component for UiNodeDialog {
    fn dialog_esc_disposition(&self) -> crate::components::component::DialogEscDisposition {
        crate::components::component::DialogEscDisposition::CloseInNormal
    }

    fn dialog_type(&self) -> DialogType {
        DialogType::Stats
    }

    fn handle_key(&mut self, key: crossterm::event::KeyEvent) -> Option<TuiMsg> {
        match key.code {
            crossterm::event::KeyCode::Up | crossterm::event::KeyCode::Char('k') => {
                self.scroll = self.scroll.saturating_sub(1);
                None
            }
            crossterm::event::KeyCode::Down | crossterm::event::KeyCode::Char('j') => {
                let max_scroll = self.lines().len().saturating_sub(1);
                if self.scroll < max_scroll {
                    self.scroll += 1;
                }
                None
            }
            crossterm::event::KeyCode::Esc | crossterm::event::KeyCode::Enter => {
                Some(TuiMsg::CloseDialog)
            }
            crossterm::event::KeyCode::PageDown => {
                self.scroll = (self.scroll + 10).min(self.lines().len().saturating_sub(1));
                None
            }
            crossterm::event::KeyCode::PageUp => {
                self.scroll = self.scroll.saturating_sub(10);
                None
            }
            crossterm::event::KeyCode::Home => {
                self.scroll = 0;
                None
            }
            crossterm::event::KeyCode::End => {
                let total = self.lines().len();
                if total > 0 {
                    self.scroll = total - 1;
                }
                None
            }
            _ => None,
        }
    }

    fn update(&mut self, msg: TuiMsg) -> Option<TuiMsg> {
        match msg {
            TuiMsg::CloseDialog => Some(TuiMsg::CloseDialog),
            _ => None,
        }
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let lines = self.lines();

        // The node's title is caller-supplied data, not a label, so the
        // primitive pads it without re-casing it.
        let title_section = Section::verbatim(&self.title, theme).focused(true);

        // Two boxes: the title, then the body box whose bottom edge is the
        // dialog's bottom edge and carries the verbs. The footer box that held
        // one hint row cost a frame and two rows the body never got back.
        let chunks = Layout::vertical([Constraint::Length(3), Constraint::Min(1)]).split(area);
        title_section.draw(chunks[0], frame.buffer_mut());

        // The content rect is read before the hint is built, because the
        // scroll position painted on that edge depends on it.
        let body_area = Section::plain(theme).inner(chunks[1]);
        let visible_lines = body_area.height as usize;
        let total_lines = lines.len();
        let max_scroll = total_lines.saturating_sub(visible_lines);

        let start_idx = self.scroll.min(max_scroll);
        let end_idx = (start_idx + visible_lines).min(total_lines);

        let display_lines: Vec<Line> = lines[start_idx..end_idx]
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

        let hint_text = footer_hint(scroll_indicator.trim())
            .render(usize::from(chunks[1].width.saturating_sub(4)).max(1));
        let body = Section::plain(theme)
            .hint(&hint_text)
            .draw(chunks[1], frame.buffer_mut());
        content_para.render(body, frame.buffer_mut());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;
    use codegg_protocol::ui::TextNode;

    fn test_theme() -> Arc<Theme> {
        Arc::new(Theme::dark())
    }

    fn make_text_node(text: &str) -> UiNode {
        UiNode::Text(TextNode {
            text: text.to_string(),
        })
    }

    #[test]
    fn test_new_dialog_stores_fields() {
        let body = make_text_node("hello");
        let dialog = UiNodeDialog::new("id1".into(), "Title".into(), body);
        assert_eq!(dialog.id(), "id1");
        assert_eq!(dialog.title(), "Title");
        assert_eq!(dialog.lines(), vec!["hello"]);
    }

    #[test]
    fn test_scroll_down_increments() {
        let body = UiNode::Container(codegg_protocol::ui::ContainerNode {
            title: None,
            children: (0..20)
                .map(|i| {
                    UiNode::Text(TextNode {
                        text: format!("line {}", i),
                    })
                })
                .collect(),
        });
        let mut dialog = UiNodeDialog::new("id".into(), "Title".into(), body);

        assert_eq!(dialog.scroll, 0);
        dialog.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Down,
            crossterm::event::KeyModifiers::empty(),
        ));
        assert_eq!(dialog.scroll, 1);
    }

    #[test]
    fn test_scroll_up_decrements() {
        let body = UiNode::Container(codegg_protocol::ui::ContainerNode {
            title: None,
            children: (0..20)
                .map(|i| {
                    UiNode::Text(TextNode {
                        text: format!("line {}", i),
                    })
                })
                .collect(),
        });
        let mut dialog = UiNodeDialog::new("id".into(), "Title".into(), body);
        dialog.scroll = 5;

        dialog.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Up,
            crossterm::event::KeyModifiers::empty(),
        ));
        assert_eq!(dialog.scroll, 4);
    }

    #[test]
    fn test_scroll_down_capped_at_last_line() {
        let body = UiNode::Container(codegg_protocol::ui::ContainerNode {
            title: None,
            children: (0..3)
                .map(|i| {
                    UiNode::Text(TextNode {
                        text: format!("line {}", i),
                    })
                })
                .collect(),
        });
        let mut dialog = UiNodeDialog::new("id".into(), "Title".into(), body);
        dialog.scroll = 2;

        dialog.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Down,
            crossterm::event::KeyModifiers::empty(),
        ));
        assert_eq!(dialog.scroll, 2);
    }

    #[test]
    fn test_scroll_up_capped_at_zero() {
        let body = make_text_node("line");
        let mut dialog = UiNodeDialog::new("id".into(), "Title".into(), body);

        dialog.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Up,
            crossterm::event::KeyModifiers::empty(),
        ));
        assert_eq!(dialog.scroll, 0);
    }

    #[test]
    fn test_esc_closes() {
        let body = make_text_node("hello");
        let mut dialog = UiNodeDialog::new("id".into(), "Title".into(), body);

        let msg = dialog.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Esc,
            crossterm::event::KeyModifiers::empty(),
        ));
        assert_eq!(msg, Some(TuiMsg::CloseDialog));
    }

    #[test]
    fn test_enter_closes() {
        let body = make_text_node("hello");
        let mut dialog = UiNodeDialog::new("id".into(), "Title".into(), body);

        let msg = dialog.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Enter,
            crossterm::event::KeyModifiers::empty(),
        ));
        assert_eq!(msg, Some(TuiMsg::CloseDialog));
    }

    #[test]
    fn test_page_down_jumps_10() {
        let body = UiNode::Container(codegg_protocol::ui::ContainerNode {
            title: None,
            children: (0..50)
                .map(|i| {
                    UiNode::Text(TextNode {
                        text: format!("line {}", i),
                    })
                })
                .collect(),
        });
        let mut dialog = UiNodeDialog::new("id".into(), "Title".into(), body);

        dialog.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::PageDown,
            crossterm::event::KeyModifiers::empty(),
        ));
        assert_eq!(dialog.scroll, 10);
    }

    #[test]
    fn test_page_up_jumps_10() {
        let body = UiNode::Container(codegg_protocol::ui::ContainerNode {
            title: None,
            children: (0..50)
                .map(|i| {
                    UiNode::Text(TextNode {
                        text: format!("line {}", i),
                    })
                })
                .collect(),
        });
        let mut dialog = UiNodeDialog::new("id".into(), "Title".into(), body);
        dialog.scroll = 25;

        dialog.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::PageUp,
            crossterm::event::KeyModifiers::empty(),
        ));
        assert_eq!(dialog.scroll, 15);
    }

    #[test]
    fn test_home_jumps_to_zero() {
        let body = UiNode::Container(codegg_protocol::ui::ContainerNode {
            title: None,
            children: (0..20)
                .map(|i| {
                    UiNode::Text(TextNode {
                        text: format!("line {}", i),
                    })
                })
                .collect(),
        });
        let mut dialog = UiNodeDialog::new("id".into(), "Title".into(), body);
        dialog.scroll = 15;

        dialog.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Home,
            crossterm::event::KeyModifiers::empty(),
        ));
        assert_eq!(dialog.scroll, 0);
    }

    #[test]
    fn test_end_jumps_to_last() {
        let body = UiNode::Container(codegg_protocol::ui::ContainerNode {
            title: None,
            children: (0..20)
                .map(|i| {
                    UiNode::Text(TextNode {
                        text: format!("line {}", i),
                    })
                })
                .collect(),
        });
        let mut dialog = UiNodeDialog::new("id".into(), "Title".into(), body);

        dialog.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::End,
            crossterm::event::KeyModifiers::empty(),
        ));
        assert_eq!(dialog.scroll, 19);
    }

    #[test]
    fn test_update_content_resets_scroll() {
        let body1 = UiNode::Container(codegg_protocol::ui::ContainerNode {
            title: None,
            children: (0..20)
                .map(|i| {
                    UiNode::Text(TextNode {
                        text: format!("old {}", i),
                    })
                })
                .collect(),
        });
        let mut dialog = UiNodeDialog::new("id".into(), "Title".into(), body1);
        dialog.scroll = 10;

        let body2 = UiNode::Container(codegg_protocol::ui::ContainerNode {
            title: None,
            children: (0..5)
                .map(|i| {
                    UiNode::Text(TextNode {
                        text: format!("new {}", i),
                    })
                })
                .collect(),
        });
        dialog.update_content(body2);

        assert_eq!(dialog.lines().len(), 5);
        assert_eq!(dialog.lines()[0], "new 0");
        assert_eq!(dialog.scroll, 0);
    }

    #[test]
    fn test_lines_flattens_ui_node() {
        let node = UiNode::Container(codegg_protocol::ui::ContainerNode {
            title: Some("Header".into()),
            children: vec![
                UiNode::Text(TextNode {
                    text: "line1".into(),
                }),
                UiNode::Text(TextNode {
                    text: "line2".into(),
                }),
            ],
        });
        let dialog = UiNodeDialog::new("id".into(), "Title".into(), node);
        assert_eq!(dialog.lines(), vec!["Header:", "line1", "line2"]);
    }

    #[test]
    fn test_lines_strips_ansi_from_text() {
        let body = UiNode::Text(TextNode {
            text: "\x1b[31mred\x1b[0m".into(),
        });
        let dialog = UiNodeDialog::new("id".into(), "Title".into(), body);
        assert_eq!(dialog.lines(), vec!["red"]);
    }

    #[test]
    fn test_dialog_type_is_plugin() {
        let body = make_text_node("hello");
        let dialog = UiNodeDialog::new("id".into(), "Title".into(), body);
        assert_eq!(dialog.dialog_type(), DialogType::Stats);
    }

    #[test]
    fn test_render_does_not_panic() {
        let body = UiNode::Container(codegg_protocol::ui::ContainerNode {
            title: Some("Test".into()),
            children: vec![
                UiNode::Text(TextNode {
                    text: "line1".into(),
                }),
                UiNode::Text(TextNode {
                    text: "line2".into(),
                }),
            ],
        });
        let backend = ratatui::backend::TestBackend::new(40, 10);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| {
                let mut dialog = UiNodeDialog::new("id".into(), "Title".into(), body);
                let area = frame.area();
                dialog.render(frame, area, &test_theme());
            })
            .unwrap();
    }

    #[test]
    fn test_render_empty_node_does_not_panic() {
        let body = UiNode::Empty;
        let backend = ratatui::backend::TestBackend::new(40, 10);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| {
                let mut dialog = UiNodeDialog::new("id".into(), "Title".into(), body);
                let area = frame.area();
                dialog.render(frame, area, &test_theme());
            })
            .unwrap();
    }

    #[test]
    fn test_page_down_capped_at_end() {
        let body = UiNode::Container(codegg_protocol::ui::ContainerNode {
            title: None,
            children: (0..5)
                .map(|i| {
                    UiNode::Text(TextNode {
                        text: format!("line {}", i),
                    })
                })
                .collect(),
        });
        let mut dialog = UiNodeDialog::new("id".into(), "Title".into(), body);

        dialog.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::PageDown,
            crossterm::event::KeyModifiers::empty(),
        ));
        assert_eq!(dialog.scroll, 4);
    }

    #[test]
    fn test_page_up_capped_at_zero() {
        let body = UiNode::Container(codegg_protocol::ui::ContainerNode {
            title: None,
            children: (0..20)
                .map(|i| {
                    UiNode::Text(TextNode {
                        text: format!("line {}", i),
                    })
                })
                .collect(),
        });
        let mut dialog = UiNodeDialog::new("id".into(), "Title".into(), body);
        dialog.scroll = 5;

        dialog.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::PageUp,
            crossterm::event::KeyModifiers::empty(),
        ));
        assert_eq!(dialog.scroll, 0);
    }

    #[test]
    fn test_end_on_empty_does_not_underflow() {
        let body = UiNode::Empty;
        let mut dialog = UiNodeDialog::new("id".into(), "Title".into(), body);

        dialog.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::End,
            crossterm::event::KeyModifiers::empty(),
        ));
        assert_eq!(dialog.scroll, 0);
    }

    #[test]
    fn test_vim_j_k() {
        let body = UiNode::Container(codegg_protocol::ui::ContainerNode {
            title: None,
            children: (0..20)
                .map(|i| {
                    UiNode::Text(TextNode {
                        text: format!("line {}", i),
                    })
                })
                .collect(),
        });
        let mut dialog = UiNodeDialog::new("id".into(), "Title".into(), body);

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
    fn the_dialog_holds_no_theme_of_its_own() {
        // This asserted that `set_theme` swapped the cached `Arc` by pointer
        // identity. There is no cache left to assert on: `UiNodeDialog::render`
        // takes the live theme from the `Component` seam and every span resolves
        // against it, so the only state that could go stale is gone. Keeping the
        // test as the assertion that the fields the constructor still takes are
        // the fields it has — the compile-time half of the contract. The
        // rendered half lives in `crates/codegg-tui/tests/tui_render/tui_theme_source_of_truth.inc` for the
        // dockable boxes.
        let body = make_text_node("hello");
        let dialog = UiNodeDialog::new("id".into(), "Title".into(), body);
        assert_eq!(dialog.id(), "id");
        assert_eq!(dialog.lines(), vec!["hello"]);
    }
}

#[cfg(test)]
mod dialog_frame {
    use super::*;
    use codegg_protocol::ui::TextNode;

    fn painted(dialog: &mut UiNodeDialog, width: u16, height: u16) -> Vec<String> {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let theme = Arc::new(Theme::default());
        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test terminal");
        terminal
            .draw(|frame| dialog.render(frame, frame.area(), &theme))
            .expect("draw");
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                    .collect()
            })
            .collect()
    }

    #[test]
    fn the_node_verbs_ride_the_bottom_edge() {
        let body = UiNode::Container(codegg_protocol::ui::ContainerNode {
            title: None,
            children: (0..40)
                .map(|i| {
                    UiNode::Text(TextNode {
                        text: format!("line {i}"),
                    })
                })
                .collect(),
        });
        let mut dialog = UiNodeDialog::new("id".into(), "Title".into(), body);
        let rows = painted(&mut dialog, 80, 20);
        let last = rows.last().expect("the box paints at least one row");
        assert!(
            last.contains("Esc/Enter close · j/k scroll · PageUp/PageDown page"),
            "the node's verbs must ride the bottom edge from the exit: {last:?}"
        );
        assert!(
            last.starts_with('└') && last.ends_with('┘'),
            "the hint row must be the content box's bottom border: {last:?}"
        );
        assert!(
            rows[..rows.len() - 1]
                .iter()
                .all(|row| !row.contains("j/k scroll")),
            "a body row still carries the verbs: {rows:#?}"
        );
    }
}
