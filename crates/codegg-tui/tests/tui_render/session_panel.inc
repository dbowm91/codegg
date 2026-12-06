use codegg_tui::app::{App, TodoEntry};
use codegg_tui::components::component::Component;
use codegg_tui::components::dialogs::snippet::{SnippetDialog, SnippetRecord};
use codegg_tui::components::session_sections::SessionPanelSelection;
use codegg_tui::components::session_vitals::{
    CacheVitals, ContextVitals, SessionVitals, SpeedVitals,
};
use codegg_tui::components::sidebar::{SidebarSnippet, SidebarWidget};
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::{Scrollbar, ScrollbarOrientation, ScrollbarState, StatefulWidget};
use ratatui::Terminal;

fn full_vitals() -> SessionVitals {
    SessionVitals {
        status: Some("ready".to_string()),
        last_turn_age: Some("5s".to_string()),
        running_for: None,
        session_id: Some("session-1".to_string()),
        session_name: Some("Session name".to_string()),
        model: Some("model-x".to_string()),
        provider: Some("provider-y".to_string()),
        thinking: Some("high".to_string()),
        context: Some(ContextVitals {
            used: 750,
            limit: 1_000,
            percentage: "75%".to_string(),
        }),
        cache: Some(CacheVitals {
            read_tokens: 800,
            new_tokens: 200,
            hit_percentage: 80,
        }),
        output_tokens: Some(200),
        speed: Some(SpeedVitals {
            tokens_per_second: 40,
            samples: vec![30, 40],
        }),
    }
}

fn render_sidebar(sidebar: &SidebarWidget, width: u16, height: u16) -> Vec<String> {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("terminal");
    terminal
        .draw(|frame| frame.render_widget(sidebar, frame.area()))
        .expect("draw");
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            let mut row = String::new();
            for x in 0..width {
                row.push_str(buffer[(x, y)].symbol());
            }
            row
        })
        .collect()
}

fn render_app(app: &mut App, width: u16, height: u16) -> Buffer {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("terminal");
    terminal.draw(|frame| app.render(frame)).expect("draw");
    terminal.backend().buffer().clone()
}

fn panel_text(buffer: &Buffer, area: Rect) -> String {
    (area.y..area.y + area.height)
        .map(|y| {
            (area.x..area.x + area.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn panel_scrollbar_column(buffer: &Buffer, area: Rect) -> Vec<String> {
    (area.y..area.y + area.height)
        .map(|y| buffer[(area.x + area.width - 1, y)].symbol().to_string())
        .collect()
}

fn scrollbar_column(
    content_length: usize,
    position: usize,
    frame_area: Rect,
    area: Rect,
) -> Vec<String> {
    let mut buffer = Buffer::empty(frame_area);
    let mut state = ScrollbarState::new(content_length).position(position);
    Scrollbar::default()
        .orientation(ScrollbarOrientation::VerticalRight)
        .begin_symbol(None)
        .end_symbol(None)
        .render(area, &mut buffer, &mut state);
    let column = area.x + area.width.saturating_sub(1);
    (area.y..area.y + area.height)
        .map(|y| buffer[(column, y)].symbol().to_string())
        .collect()
}

#[test]
fn vitals_render_at_100_60_and_40_columns() {
    let mut sidebar = SidebarWidget::default();
    sidebar.set_session_vitals(full_vitals());
    for width in [100, 60, 40] {
        let text = render_sidebar(&sidebar, width, 45).join("\n");
        for fact in [
            "Session name",
            "session-",
            "model-x",
            "provider-y",
            "high",
            "CONTEXT",
            "75%",
            "CACHE",
            "80%",
            "SPEED (TURN)",
            "40 tok/s",
            "out 200",
            "write –",
        ] {
            assert!(
                text.contains(fact),
                "missing {fact:?} at width {width}: {text}"
            );
        }
    }
}

#[test]
fn session_panel_renders_unavailable_turn_vitals_explicitly() {
    let mut sidebar = SidebarWidget::default();
    sidebar.set_session_vitals(SessionVitals {
        status: Some("ready".to_string()),
        session_id: Some("session-1".to_string()),
        context: Some(ContextVitals {
            used: 0,
            limit: 1_000,
            percentage: "0%".to_string(),
        }),
        ..SessionVitals::default()
    });

    let text = render_sidebar(&sidebar, 100, 45).join("\n");
    for fact in [
        "LAST TURN",
        "SPEED (TURN)",
        "– tok/s",
        "avg – · peak – · out –",
        "–% hit · idle –",
        "read – · write – · new –",
    ] {
        assert!(text.contains(fact), "missing {fact:?}: {text}");
    }
}

#[test]
fn selected_sections_paint_only_in_configured_order_after_pinned_vitals() {
    let mut sidebar = SidebarWidget::default();
    sidebar.set_session_vitals(SessionVitals {
        status: Some("ready".to_string()),
        session_id: Some("session-1".to_string()),
        ..SessionVitals::default()
    });
    sidebar.set_todos(vec![TodoEntry {
        content: "todo-marker".to_string(),
        status: "pending".to_string(),
        priority: String::new(),
    }]);
    sidebar.set_goal(Some("goal-marker".to_string()));
    assert!(!SessionPanelSelection::default().contains_id("git"));
    assert!(!SessionPanelSelection::default().contains_id("config"));
    sidebar.set_sections(SessionPanelSelection::from_ids(&[
        "todos".to_string(),
        "git".to_string(),
        "config".to_string(),
        "goal".to_string(),
    ]));

    let text = render_sidebar(&sidebar, 100, 45).join("\n");
    let todo = text.find("Todos (1)").expect("Todos section");
    let git = text.find(" Git ").expect("selected Git section");
    let config = text.find(" Config ").expect("selected Config section");
    let goal = text.find("Goal").expect("Goal section");
    assert!(
        todo < git && git < config && config < goal,
        "selection order must determine paint order: {text}"
    );
    assert!(text.find("SPEED (TURN)").expect("pinned graphical vitals") < todo);
    assert!(text.contains("– tok/s"));
    assert!(text.contains("todo-marker"));
    assert!(text.contains("goal-marker"));
    assert!(text.contains(" Git "));
    assert!(text.contains(" Config "));
    assert!(!text.contains("no session"));
}

#[test]
fn the_session_panel_renders_in_a_twenty_row_viewport() {
    let mut sidebar = SidebarWidget::default();
    sidebar.set_session_vitals(full_vitals());
    let rows = render_sidebar(&sidebar, 60, 20);
    assert_eq!(rows.len(), 20);
    let text = rows.join("\n");
    assert!(text.contains("CONTEXT"));
    assert!(text.contains("75%"));
    assert!(text.contains("SPEED (TURN)"));
    assert!(text.contains("40 tok/s"));
}

#[test]
fn session_panel_scrolls_to_last_todo_and_uses_content_length_for_scrollbar() {
    let width = 100;
    let height = 20;
    let frame_area = Rect::new(0, 0, width, height);
    let todos: Vec<TodoEntry> = (0..48)
        .map(|row| TodoEntry {
            content: if row == 47 {
                "final-row".to_string()
            } else {
                format!("todo-{row:02}")
            },
            status: "pending".to_string(),
            priority: String::new(),
        })
        .collect();
    let mut app = App::new_for_testing("/tmp".into());
    app.todos = todos.clone();
    app.sidebar.set_todos(todos);

    render_app(&mut app, width, height);
    let area = app
        .sidebar_area
        .expect("App::render paints the session panel");
    let viewport_length = area.height.saturating_sub(2) as usize;
    let max_scroll = app.sidebar.max_scroll(area);
    let content_length = max_scroll + viewport_length;
    assert!(content_length > viewport_length);
    let step = (viewport_length / 3).max(1);
    assert!(max_scroll > step);

    app.sidebar.scroll_down(area);
    let position = step.min(max_scroll);
    let buffer = render_app(&mut app, width, height);
    let painted_scrollbar = panel_scrollbar_column(&buffer, area);
    let content_extent = scrollbar_column(content_length, position, frame_area, area);
    let viewport_extent = scrollbar_column(viewport_length, position, frame_area, area);
    assert_eq!(
        painted_scrollbar,
        content_extent,
        "scrollbar extent must be content length {content_length}, not viewport {viewport_length}, at position {position}"
    );
    assert_ne!(painted_scrollbar, viewport_extent);

    for _ in 0..max_scroll {
        app.sidebar.scroll_down(area);
    }
    let buffer = render_app(&mut app, width, height);
    assert!(panel_text(&buffer, area).contains("final-row"));
    assert_eq!(
        panel_scrollbar_column(&buffer, area),
        scrollbar_column(content_length, max_scroll, frame_area, area)
    );
}

#[test]
fn empty_session_sections_remain_visible_without_a_bound_catalogue() {
    let sidebar = SidebarWidget::default();
    let text = render_sidebar(&sidebar, 100, 45).join("\n");
    assert!(
        !text.contains("Skills (0)"),
        "unavailable is not an empty catalogue: {text}"
    );
    assert!(!text.contains("No skills"), "{text}");

    for fact in [
        "Todos (0)",
        "No todos",
        "Subagents (0)",
        "No subagents",
        "Jobs (0)",
        "No jobs",
        "Skills unavailable",
    ] {
        assert!(text.contains(fact), "missing {fact:?}: {text}");
    }
}

#[test]
fn mcp_server_and_unavailable_rows_render_at_100_60_and_40_columns() {
    for width in [100, 60, 40] {
        let mut available = SidebarWidget::default();
        available.set_mcp_servers(Some(codegg_protocol::core::McpServerListDto {
            servers: vec![codegg_protocol::core::McpServerDto {
                name: "gh".into(),
                origin: codegg_protocol::core::McpServerOriginDto::Configured,
                status: codegg_protocol::core::McpServerStatusDto::Connected,
                tool_count: 2,
            }],
            total_count: 1,
        }));
        let available_text = render_sidebar(&available, width, 45).join("\n");
        assert!(
            available_text.contains("MCP Servers (1)"),
            "{available_text}"
        );
        assert!(available_text.contains("gh"), "{available_text}");
        assert!(available_text.contains("connected"), "{available_text}");
        assert!(
            available_text.contains("Skills unavailable"),
            "{available_text}"
        );
        assert!(!available_text.contains("Skills (0)"));

        let unavailable = SidebarWidget::default();
        let unavailable_text = render_sidebar(&unavailable, width, 45).join("\n");
        assert!(
            unavailable_text.contains("MCP servers unavailable"),
            "width {width}: {unavailable_text}"
        );
        assert!(!unavailable_text.contains("MCP Servers (0)"));
        assert!(unavailable_text.contains("Skills unavailable"));
        assert!(!unavailable_text.contains("Skills (0)"));
    }
}

#[test]
fn the_snippet_section_reports_its_row_count_and_says_unavailable_when_the_answer_is_unknown() {
    let mut listed = SidebarWidget::default();
    listed.set_snippets(vec![
        SidebarSnippet {
            id: "s1".to_string(),
            title: "daily".to_string(),
        },
        SidebarSnippet {
            id: "s2".to_string(),
            title: "weekly".to_string(),
        },
        SidebarSnippet {
            id: "s3".to_string(),
            title: "release".to_string(),
        },
    ]);
    for width in [100, 60, 40] {
        let text = render_sidebar(&listed, width, 45).join("\n");
        assert!(
            text.contains("Snippets (3)"),
            "width {width}: the header must carry the row count: {text}"
        );
        for title in ["daily", "weekly", "release"] {
            assert!(
                text.contains(title),
                "width {width}: missing {title}: {text}"
            );
        }
    }

    let mut unknown = SidebarWidget::default();
    unknown.set_snippets_unavailable("unknown request tag".to_string());
    let text = render_sidebar(&unknown, 100, 45).join("\n");
    assert!(text.contains("snippets unavailable"), "{text}");
    assert!(
        !text.contains("Snippets (0)"),
        "an unknown answer must never paint a count of zero: {text}"
    );
}

#[test]
fn the_snippet_box_paints_a_hostile_title_as_one_bounded_row() {
    let theme = std::sync::Arc::new(codegg_tui::theme::Theme::dark());
    let mut dialog = SnippetDialog::new(std::sync::Arc::clone(&theme));
    dialog.set_records(vec![SnippetRecord {
        id: "s1".to_string(),
        title: "line\none\u{7}two".to_string(),
        body: "echohi".to_string(),
        revision: 1,
    }]);
    for width in [100, 60, 40] {
        let mut terminal = Terminal::new(TestBackend::new(width, 30)).expect("terminal");
        terminal
            .draw(|frame| dialog.render(frame, frame.area(), &theme))
            .expect("draw");
        let buffer = terminal.backend().buffer();
        let rows: Vec<String> = (0..30)
            .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect())
            .collect();
        let hits = rows.iter().filter(|row| row.contains("line")).count();
        assert_eq!(
            hits, 1,
            "width {width}: a title with a newline and a control character paints one row: {rows:?}"
        );
        assert!(
            rows.iter().any(|row| row.contains("Snippets")),
            "width {width}: the box must paint its own title: {rows:?}"
        );
    }
}
