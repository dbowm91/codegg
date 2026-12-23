use codegg::protocol::core::MediaPartDto;
use ratatui::layout::Rect;
use ratatui::prelude::Buffer;
use ratatui::widgets::{Paragraph, Widget, Wrap};

pub struct MediaPlaceholder<'a> {
    media: &'a MediaPartDto,
}

impl<'a> MediaPlaceholder<'a> {
    pub fn new(media: &'a MediaPartDto) -> Self {
        Self { media }
    }

    fn kind_label(&self) -> &'static str {
        if self.media.media_type.starts_with("image/") {
            "image"
        } else if self.media.media_type.starts_with("audio/") {
            "audio"
        } else if self.media.media_type.starts_with("video/") {
            "video"
        } else {
            "document"
        }
    }

    fn size_label(&self) -> String {
        if self.media.size_bytes < 1024 {
            format!("{} B", self.media.size_bytes)
        } else {
            format!("{} KB", self.media.size_bytes.saturating_add(512) / 1024)
        }
    }

    pub(crate) fn text(&self) -> String {
        let dimensions = match (self.media.width, self.media.height) {
            (Some(width), Some(height)) => format!(" {width}x{height}"),
            _ => String::new(),
        };
        format!(
            "[{}{} {} {}]",
            self.kind_label(),
            dimensions,
            self.size_label(),
            self.media.handle
        )
    }
}

impl Widget for MediaPlaceholder<'_> {
    fn render(self, area: Rect, buffer: &mut Buffer) {
        Paragraph::new(self.text())
            .wrap(Wrap { trim: true })
            .render(area, buffer);
    }
}
