use std::path::{Path, PathBuf};
use std::sync::Arc;

use crossterm::event::KeyEvent;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::super::super::theme::Theme;
use super::super::component::{Component, DialogType};
use super::super::section::Section;
use crate::app::TuiMsg;
use crate::components::hint_line::HintLine;

const MAX_PREVIEW_LINES: usize = 500;
const MAX_FILE_SIZE: usize = 1024 * 1024;

#[derive(Clone)]
pub struct SourcePreviewDialog {
    pub path: PathBuf,
    pub line: Option<u32>,
    pub context_radius: usize,
    pub lines: Vec<SourcePreviewLine>,
    pub error: Option<String>,
    pub scroll: u16,
    /// Optional label indicating where the preview was opened from,
    /// e.g. "Security Review Finding".
    pub origin_label: Option<String>,
}

#[derive(Clone)]
pub struct SourcePreviewLine {
    pub number: u32,
    pub text: String,
    pub highlighted: bool,
}

impl SourcePreviewDialog {
    pub fn new(path: PathBuf, line: Option<u32>) -> Self {
        let context_radius = 10;
        let (lines, error) = Self::read_file(&path, line, context_radius);
        Self {
            path,
            line,
            context_radius,
            lines,
            error,
            scroll: 0,
            origin_label: None,
        }
    }

    pub fn with_origin(path: PathBuf, line: Option<u32>, origin_label: String) -> Self {
        let context_radius = 10;
        let (lines, error) = Self::read_file(&path, line, context_radius);
        Self {
            path,
            line,
            context_radius,
            lines,
            error,
            scroll: 0,
            origin_label: Some(origin_label),
        }
    }

    fn read_file(
        path: &Path,
        highlight_line: Option<u32>,
        context_radius: usize,
    ) -> (Vec<SourcePreviewLine>, Option<String>) {
        let content = match std::fs::read(path) {
            Ok(bytes) => {
                if bytes.len() > MAX_FILE_SIZE {
                    return (
                        Vec::new(),
                        Some(format!(
                            "File too large ({} bytes, max {})",
                            bytes.len(),
                            MAX_FILE_SIZE
                        )),
                    );
                }
                match String::from_utf8(bytes) {
                    Ok(s) => s,
                    Err(_) => {
                        return (
                            Vec::new(),
                            Some("File is not valid UTF-8 (binary file?)".to_string()),
                        );
                    }
                }
            }
            Err(e) => return (Vec::new(), Some(format!("Cannot read file: {e}"))),
        };

        let all_lines: Vec<&str> = content.lines().collect();
        if all_lines.len() > MAX_PREVIEW_LINES {
            return (
                Vec::new(),
                Some(format!(
                    "File too long ({} lines, max {})",
                    all_lines.len(),
                    MAX_PREVIEW_LINES
                )),
            );
        }

        let highlight = highlight_line.unwrap_or(0) as usize;
        let start = if highlight > 0 {
            highlight.saturating_sub(1).saturating_sub(context_radius)
        } else {
            0
        };
        let end = (highlight + context_radius).min(all_lines.len());

        let preview_lines: Vec<SourcePreviewLine> = all_lines[start..end]
            .iter()
            .enumerate()
            .map(|(i, text)| SourcePreviewLine {
                number: (start + i + 1) as u32,
                text: text.to_string(),
                highlighted: highlight_line.is_some_and(|hl| hl == (start + i + 1) as u32),
            })
            .collect();

        (preview_lines, None)
    }

    fn visible_lines(&self, height: usize) -> &[SourcePreviewLine] {
        let start = self.scroll as usize;
        let end = (start + height).min(self.lines.len());
        if start < self.lines.len() {
            &self.lines[start..end]
        } else {
            &[]
        }
    }
}

impl Component for SourcePreviewDialog {
    fn dialog_esc_disposition(&self) -> crate::components::component::DialogEscDisposition {
        crate::components::component::DialogEscDisposition::CloseInNormal
    }
    fn handle_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        match key.code {
            crossterm::event::KeyCode::Up | crossterm::event::KeyCode::Char('k')
                if key.modifiers.is_empty() =>
            {
                self.scroll = self.scroll.saturating_sub(1);
                None
            }
            crossterm::event::KeyCode::Down | crossterm::event::KeyCode::Char('j')
                if key.modifiers.is_empty() =>
            {
                if (self.scroll as usize) + 1 < self.lines.len() {
                    self.scroll = self.scroll.saturating_add(1);
                }
                None
            }
            crossterm::event::KeyCode::PageDown => {
                self.scroll = self.scroll.saturating_add(10);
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
                self.scroll = self.lines.len().saturating_sub(1) as u16;
                None
            }
            crossterm::event::KeyCode::Esc | crossterm::event::KeyCode::Char('q') => {
                Some(TuiMsg::CloseDialog)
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
        if area.height < 4 || area.width < 20 {
            return;
        }

        // A bare key is its own item: this box has no declared keymap above it,
        // so `PgUp/PgDn` and `Home/End` name the keys without inventing a verb
        // the surface does not use. The line count is a value, which is the
        // empty-verb form.
        let footer_text = HintLine::from_items(&[
            ("q/Esc", "close"),
            ("j/k/↑/↓", "scroll"),
            ("PgUp/PgDn", ""),
            ("Home/End", ""),
            (
                &format!(
                    "{}/{} lines",
                    (self.scroll as usize + 1).min(self.lines.len()),
                    self.lines.len()
                ),
                "",
            ),
        ])
        .render(usize::from(area.width.saturating_sub(4)));

        // One section owns the edge, the title and the verb row. The header
        // line below it is content — the file and where the preview was opened
        // from — and the code gets every remaining row.
        let inner = Section::new("Source Preview", theme)
            .focused(true)
            .hint(&footer_text)
            .draw(area, frame.buffer_mut());
        let content_height = inner.height.saturating_sub(1);
        if content_height == 0 {
            return;
        }
        let chunks =
            Layout::vertical([Constraint::Length(1), Constraint::Min(content_height)]).split(inner);

        let filename = self
            .path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| self.path.display().to_string());
        let line_str = self.line.map(|l| format!(":{}", l)).unwrap_or_default();
        let header_text = if let Some(ref origin) = self.origin_label {
            format!("{}{} — {}", filename, line_str, origin)
        } else {
            format!("{}{}", filename, line_str)
        };
        let header_para = Paragraph::new(Line::from(Span::styled(
            header_text,
            Style::default()
                .fg(theme.primary)
                .add_modifier(Modifier::BOLD),
        )));
        frame.render_widget(header_para, chunks[0]);

        let content_inner = chunks[1];

        if let Some(ref err) = self.error {
            let err_para = Paragraph::new(Line::from(Span::styled(
                err.clone(),
                Style::default().fg(theme.error),
            )));
            frame.render_widget(err_para, content_inner);
        } else {
            let visible = self.visible_lines(content_inner.height as usize);
            let lines: Vec<Line> = visible
                .iter()
                .map(|pl| {
                    let line_style = if pl.highlighted {
                        Style::default()
                            .fg(theme.primary)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(theme.foreground)
                    };
                    let num_style = Style::default().fg(theme.muted);
                    Line::from(vec![
                        Span::styled(format!("{:>4} ", pl.number), num_style),
                        Span::styled(pl.text.clone(), line_style),
                    ])
                })
                .collect();
            let para = Paragraph::new(lines);
            frame.render_widget(para, content_inner);
        }
    }

    fn dialog_type(&self) -> DialogType {
        DialogType::SourcePreview
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn dialog() -> SourcePreviewDialog {
        SourcePreviewDialog {
            path: PathBuf::from("/src/main.rs"),
            line: Some(3),
            context_radius: 2,
            lines: (1..=3)
                .map(|number| SourcePreviewLine {
                    number,
                    text: format!("line {number}"),
                    highlighted: number == 3,
                })
                .collect(),
            error: None,
            scroll: 0,
            origin_label: None,
        }
    }

    /// One modal render, as rows of text including both border rows.
    fn rows(dialog: &mut SourcePreviewDialog, width: u16, height: u16) -> Vec<String> {
        let theme = Arc::new(Theme::dark());
        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test terminal");
        terminal
            .draw(|frame| Component::render(dialog, frame, frame.area(), &theme))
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

    /// The verbs belong to the frame, on its bottom edge.
    ///
    /// The box used to stack three bordered chunks: a header, the code and a
    /// footer that existed only to say the keys. The footer box is gone and the
    /// header is a content row inside the one frame.
    #[test]
    fn the_verbs_sit_on_the_bottom_edge_and_not_on_a_body_row() {
        let mut d = dialog();
        let rows = rows(&mut d, 70, 12);
        let hint = "q/Esc close";
        let bottom = rows.last().expect("a bottom edge").clone();
        assert!(
            bottom.contains(hint),
            "the verbs must be painted on the bottom edge: {bottom:?}"
        );
        assert!(
            !rows[1..rows.len() - 1].iter().any(|row| row.contains(hint)),
            "the same verbs must not also be a body row: {rows:?}"
        );
        assert!(
            rows[1..rows.len() - 1]
                .iter()
                .any(|row| row.contains("main.rs:3")),
            "the file and its line stay in the body: {rows:?}"
        );
    }
}
