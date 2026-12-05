use crossterm::event::KeyEvent;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget, Wrap};
use ratatui::Frame;
use std::sync::Arc;

use super::super::super::theme::Theme;
use super::super::component::{Component, DialogType};
use super::super::section::Section;
use crate::app::TuiMsg;
use crate::components::hint_line::HintLine;
use codegg::util::clipboard;

#[derive(Clone)]
pub struct ShareDialog {
    pub theme: Arc<Theme>,
    pub share_url: String,
    pub copied: bool,
    qr_code: Option<String>,
}

impl ShareDialog {
    pub fn new(theme: Arc<Theme>) -> Self {
        Self {
            theme,
            share_url: String::new(),
            copied: false,
            qr_code: None,
        }
    }

    pub fn set_theme(&mut self, theme: &Arc<Theme>) {
        self.theme = Arc::clone(theme);
    }

    pub fn set_url(&mut self, url: String) {
        self.share_url = url.clone();
        self.copied = false;
        self.qr_code = Self::generate_qr_code(&url);
    }

    pub fn copy_url(&mut self) -> bool {
        if let Err(e) = clipboard::copy_to_clipboard(&self.share_url) {
            tracing::warn!("Failed to copy to clipboard: {}", e);
            return false;
        }
        self.copied = true;
        true
    }

    fn generate_qr_code(data: &str) -> Option<String> {
        if data.is_empty() {
            return None;
        }
        let qr_result = qrcode::QrCode::new(data.as_bytes());
        let qr = match qr_result {
            Ok(qr) => qr,
            Err(e) => {
                tracing::debug!("QR generation failed for '{}': {:?}", data, e);
                return None;
            }
        };
        let size = qr.width();
        if size == 0 || size > 64 {
            tracing::debug!("QR size check failed: size={}", size);
            return None;
        }

        let ascii: String = qr.render().light_color(' ').dark_color('#').build();

        Some(ascii)
    }

    fn build_lines(&self, theme: &Theme) -> Vec<Line<'static>> {
        let mut lines: Vec<Line<'static>> = vec![
            Line::from(Span::styled(
                " Share Session ",
                Style::default()
                    .fg(theme.primary)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from(vec![Span::styled(
                "Share this session with others by copying the URL below:",
                Style::default().fg(theme.muted),
            )]),
            Line::from(""),
            {
                let url_style = if self.copied {
                    Style::default().fg(theme.success)
                } else {
                    Style::default().fg(theme.primary)
                };
                Line::from(Span::styled(format!("  {}  ", self.share_url), url_style))
            },
            Line::from(""),
            {
                let btn_text = if self.copied {
                    "[ Copied! ]"
                } else {
                    "[ Copy URL ]"
                };
                let btn_style = if self.copied {
                    Style::default()
                        .fg(theme.success)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                        .fg(theme.primary)
                        .add_modifier(Modifier::BOLD)
                };
                Line::from(Span::styled(btn_text, btn_style))
            },
            Line::from(""),
            Line::from(Span::styled(
                " QR code for mobile viewing:",
                Style::default().fg(theme.muted),
            )),
        ];

        if let Some(ref qr) = self.qr_code {
            for line in qr.lines() {
                lines.push(Line::from(Span::styled(
                    format!(" {}", line),
                    Style::default().fg(theme.primary),
                )));
            }
        } else {
            lines.push(Line::from(Span::styled(
                "  (QR code generation not available)",
                Style::default().fg(theme.muted),
            )));
        }
        lines
    }

    /// The verbs this box dispatches, painted on the box's bottom edge.
    ///
    /// `handle_key` answers both in either render path, so both paths paint
    /// the same row — the frame owns it, and it is never a body line.
    fn hint(&self) -> HintLine {
        HintLine::from_items(&[("Esc", "close"), ("Enter", "copy")])
    }

    /// The body rows this box asks for: the fixed block plus the QR block,
    /// which is as tall as the URL's code (or the one-line notice when none
    /// could be built).
    fn body_rows(&self) -> u16 {
        let qr_rows = self.qr_code.as_ref().map_or(1, |qr| qr.lines().count());
        u16::try_from(9 + qr_rows).unwrap_or(u16::MAX)
    }

    fn paragraph(&self, theme: &Theme) -> Paragraph<'static> {
        // The frame is drawn by `Section` in `render`; this is the body alone.
        Paragraph::new(self.build_lines(theme)).wrap(Wrap { trim: true })
    }
}

impl Default for ShareDialog {
    fn default() -> Self {
        Self::new(Arc::new(Theme::dark()))
    }
}

impl Widget for &ShareDialog {
    fn render(self, area: Rect, buf: &mut ratatui::prelude::Buffer) {
        let hint_text = self
            .hint()
            .render(usize::from(area.width.saturating_sub(4)).max(1));
        let inner = Section::new("Share Session", &self.theme)
            .focused(true)
            .hint(&hint_text)
            .draw(area, buf);
        self.paragraph(&self.theme).render(inner, buf);
    }
}

impl Component for ShareDialog {
    fn dialog_esc_disposition(&self) -> crate::components::component::DialogEscDisposition {
        crate::components::component::DialogEscDisposition::CloseInNormal
    }
    fn handle_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        match key.code {
            crossterm::event::KeyCode::Enter => Some(TuiMsg::CopyShareUrl),
            crossterm::event::KeyCode::Esc => Some(TuiMsg::CloseDialog),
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
        let hint_text = self
            .hint()
            .render(usize::from(area.width.saturating_sub(4)).max(1));
        let inner = Section::new("Share Session", theme)
            .focused(true)
            .hint(&hint_text)
            .draw(area, frame.buffer_mut());
        self.paragraph(theme).render(inner, frame.buffer_mut());
    }

    /// The body is the fixed block plus the URL's QR code, so the box states
    /// its own height rather than taking the legacy 60x50 popup around it.
    fn preferred_area(&self, available: Rect) -> Rect {
        crate::components::dialog_size::preferred_rows(
            available,
            Section::owned_height(self.body_rows()),
        )
    }

    fn dialog_type(&self) -> DialogType {
        DialogType::Share
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::component::Component;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    #[test]
    fn test_qr_code_generation() {
        let qr = ShareDialog::generate_qr_code("https://example.com");
        assert!(qr.is_some());
        let qr_str = qr.unwrap();
        assert!(!qr_str.is_empty());
        assert!(qr_str.contains('#') || qr_str.contains(' '));
    }

    #[test]
    fn test_qr_code_empty() {
        let qr = ShareDialog::generate_qr_code("");
        assert!(qr.is_none());
    }

    #[test]
    fn widget_and_component_render_paths_are_equivalent() {
        for (url, copied) in [("", false), ("https://example.com", true)] {
            let theme = Arc::new(Theme::dark());
            let mut widget_dialog = ShareDialog::new(Arc::clone(&theme));
            widget_dialog.set_url(url.to_string());
            widget_dialog.copied = copied;

            let mut widget_terminal = Terminal::new(TestBackend::new(80, 40)).unwrap();
            widget_terminal
                .draw(|frame| frame.render_widget(&widget_dialog, frame.area()))
                .unwrap();

            let mut component_dialog = widget_dialog.clone();
            let mut component_terminal = Terminal::new(TestBackend::new(80, 40)).unwrap();
            component_terminal
                .draw(|frame| {
                    let area = frame.area();
                    Component::render(&mut component_dialog, frame, area, &theme);
                })
                .unwrap();

            assert_eq!(
                widget_terminal.backend().buffer(),
                component_terminal.backend().buffer(),
                "render paths diverged for url={url:?} copied={copied}"
            );
        }
    }
}

#[cfg(test)]
mod dialog_frame {
    use super::*;

    fn painted(dialog: &mut ShareDialog, width: u16, height: u16) -> Vec<String> {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let theme = Arc::new(Theme::dark());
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
    fn share_navigation_keys_have_no_effect() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let mut dialog = ShareDialog::new(Arc::new(Theme::dark()));
        dialog.set_url("https://example.com/s/abc".to_string());
        let before = painted(&mut dialog, 80, 40);
        for code in [
            KeyCode::Up,
            KeyCode::Char('k'),
            KeyCode::Down,
            KeyCode::Char('j'),
        ] {
            assert!(dialog
                .handle_key(KeyEvent::new(code, KeyModifiers::NONE))
                .is_none());
        }
        assert_eq!(painted(&mut dialog, 80, 40), before);
    }

    #[test]
    fn the_share_verbs_ride_the_bottom_edge() {
        let theme = Arc::new(Theme::dark());
        let mut dialog = ShareDialog::new(Arc::clone(&theme));
        dialog.set_url("https://example.com/s/abc".to_string());
        let rows = painted(&mut dialog, 80, 40);
        let last = rows.last().expect("the box paints at least one row");
        assert!(
            last.contains("Esc close · Enter copy"),
            "the share box's verbs must ride its bottom edge: {last:?}"
        );
        assert!(
            last.starts_with('└') && last.ends_with('┘'),
            "the hint row must be the box's bottom border: {last:?}"
        );
        assert!(
            rows[..rows.len() - 1]
                .iter()
                .all(|row| !row.contains("Enter copy")),
            "a body row still carries the verbs: {rows:#?}"
        );
    }
}
