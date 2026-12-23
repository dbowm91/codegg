use codegg::protocol::core::MediaPartDto;
use codegg_tui::components::media_placeholder::MediaPlaceholder;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::Terminal;

fn render_placeholders(width: u16) -> String {
    let image = MediaPartDto {
        media_type: "image/png".to_string(),
        handle: "ctx://tool/s/0/image".to_string(),
        size_bytes: 86_016,
        name: Some("chart.png".to_string()),
        width: Some(1440),
        height: Some(900),
    };
    let document = MediaPartDto {
        media_type: "application/pdf".to_string(),
        handle: "ctx://tool/s/0/document".to_string(),
        size_bytes: 86_016,
        name: Some("report.pdf".to_string()),
        width: None,
        height: None,
    };
    let backend = TestBackend::new(width, 10);
    let mut terminal = Terminal::new(backend).expect("test terminal");
    terminal
        .draw(|frame| {
            frame.render_widget(MediaPlaceholder::new(&image), Rect::new(0, 0, width, 5));
            frame.render_widget(MediaPlaceholder::new(&document), Rect::new(0, 5, width, 5));
        })
        .expect("render media placeholders");
    let buffer = terminal.backend().buffer();
    (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn media_placeholder_names_kind_size_and_handle_at_100_and_40_columns() {
    for width in [100, 40] {
        let rendered = render_placeholders(width);
        for required in [
            "image",
            "1440x900",
            "84 KB",
            "ctx://tool/s/0/image",
            "document",
            "ctx://tool/s/0/document",
        ] {
            assert!(
                rendered.contains(required),
                "width {width}: expected {required:?} in placeholder\n{rendered}"
            );
        }
    }
}
