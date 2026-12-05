use codegg_tui::app::App;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::Terminal;

fn render(app: &mut App, width: u16, height: u16) -> Buffer {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test terminal");
    terminal.draw(|frame| app.render(frame)).expect("draw");
    terminal.backend().buffer().clone()
}

fn frame_text(buffer: &Buffer) -> String {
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
fn session_sections_are_present_and_empty_without_session_or_snapshot() {
    let mut app = App::new_for_testing("/tmp".into());
    assert!(app.session_state.session.is_none());
    assert!(app.agent_state.snapshot.is_none());
    assert!(app.projection_client.active_snapshot().is_none());

    let text = frame_text(&render(&mut app, 150, 45));
    for (header, empty_line) in [
        ("Todos (0)", "No todos"),
        ("Subagents (0)", "No subagents"),
        ("Jobs (0)", "No jobs"),
    ] {
        assert!(
            text.contains(header),
            "missing section header {header:?}: {text}"
        );
        assert!(
            text.contains(empty_line),
            "missing empty state {empty_line:?}: {text}"
        );
    }
    assert!(!text.contains("has nothing to show yet"), "{text}");
    assert!(!text.contains("press i for a shell"), "{text}");
}
