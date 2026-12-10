//! Narrow-width and empty-state render regressions.

use std::sync::Arc;

use codegg_tui::app::{App, Dialog};
use codegg_tui::commands::queue::open_queue_box;
use codegg_tui::components::component::Component;
use codegg_tui::components::dialogs::info::{InfoDialog, InfoType};
use codegg_tui::components::dialogs::task_view::{TaskViewDialog, TaskViewSnapshot};
use codegg_tui::panels::{PanelPlacement, SidePanelId};
use codegg_tui::theme::Theme;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::Terminal;

fn render_component<C: Component>(component: &mut C, width: u16, height: u16) -> Vec<String> {
    render_component_in(component, width, height, Rect::new(0, 0, width, height))
}

fn render_component_in<C: Component>(
    component: &mut C,
    width: u16,
    height: u16,
    area: Rect,
) -> Vec<String> {
    let theme = Arc::new(Theme::dark());
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test terminal");
    terminal
        .draw(|frame| component.render(frame, area, &theme))
        .expect("render component");
    terminal
        .backend()
        .buffer()
        .content()
        .chunks(width as usize)
        .map(|row| row.iter().map(|cell| cell.symbol()).collect())
        .collect()
}

fn render_app(app: &mut App, width: u16, height: u16) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test terminal");
    terminal
        .draw(|frame| app.render(frame))
        .expect("render app");
    terminal
        .backend()
        .buffer()
        .content()
        .chunks(width as usize)
        .map(|row| row.iter().map(|cell| cell.symbol()).collect())
        .collect()
}

#[test]
fn empty_context_cost_and_usage_boxes_paint_no_explanatory_prose() {
    let cases = [
        (InfoType::Context, "Context"),
        (InfoType::Cost, "Cost"),
        (InfoType::Usage, "Usage"),
    ];
    for (info_type, title) in cases {
        let mut dialog = InfoDialog::new(Arc::new(Theme::dark()), info_type, Vec::new());
        let rows = render_component(&mut dialog, 80, 24);
        let rendered = rows.join("\n");
        assert!(
            rendered.contains(title),
            "the frame must identify itself by title: {rows:#?}"
        );
        for (row_number, row) in rows.iter().enumerate() {
            // Strip only the known frame chrome. Every other rendered cell in
            // the box must be blank or the owner's single-character marker.
            let payload: String = row
                .replace(title, "")
                .replace("Esc/Enter close · j/k scroll", "")
                .chars()
                .filter(|ch| !"┌┐└┘─│·".contains(*ch) && !ch.is_whitespace())
                .collect();
            assert!(
                payload.is_empty() || payload == "—",
                "empty {title} row {row_number} must contain no prose: {row:?}"
            );
        }
    }
}

#[test]
fn queue_action_opens_for_the_selected_session() {
    let mut app = App::new_for_testing("/tmp".into());
    let tab = app
        .project_tabs
        .active_mut()
        .expect("a testing app has one project tab");
    tab.session_id = Some("queue-render-session".into());
    app.session_state.session = Some(codegg::session::Session {
        id: "queue-render-session".into(),
        ..Default::default()
    });

    open_queue_box(&mut app);

    assert!(
        matches!(app.ui_state.dialog, Dialog::Queue),
        "the queue action must mount its dialog"
    );
    let rows = render_app(&mut app, 80, 24);
    let text = rows.concat();
    assert!(
        text.contains("Queue"),
        "the queue must be visible: {rows:#?}"
    );
}

#[test]
fn transient_toast_floats_over_the_transcript_and_never_into_the_composer() {
    let mut app = App::new_for_testing("/tmp".into());
    app.messages_state
        .toasts
        .warning("A transient banner that must not cover the home prompt or its hint");
    let rows = render_app(&mut app, 150, 45);
    let text = rows.join("\n");
    assert!(
        text.contains("Type a prompt to begin"),
        "a floating banner is transient, so the home greeting stays on screen: {rows:#?}"
    );
    let toast = app
        .frame_plan
        .toast
        .expect("the banner has a planned overlay");
    assert!(
        toast.y + toast.height <= app.frame_plan.prompt.y,
        "the banner floats above the composer, never into it: toast={toast:?}"
    );

    let narrow = render_app(&mut app, 80, 24).join("\n");
    assert!(
        !narrow.is_empty(),
        "a narrow frame still renders with a banner on it"
    );
    let toast = app
        .frame_plan
        .toast
        .expect("the banner keeps its overlay at the narrow width");
    assert!(
        toast.y + toast.height <= app.frame_plan.prompt.y,
        "the narrow frame owes the composer its rows too: toast={toast:?}"
    );
}

#[test]
fn dialog_frame_is_bounded_to_the_available_terminal() {
    let mut dialog = InfoDialog::new(Arc::new(Theme::dark()), InfoType::Logs, Vec::new());
    let screen = Rect::new(0, 0, 80, 24);
    let rect = dialog.preferred_area(screen);
    assert!(rect.x + rect.width <= screen.width && rect.y + rect.height <= screen.height);
    let rows = render_component(&mut dialog, 80, 24);
    assert_eq!(rows.len(), 24);
}

#[test]
fn notification_history_stays_inside_the_main_pane_beside_a_sidebar() {
    let mut app = App::new_for_testing("/tmp".into());
    app.panel_host
        .dock(SidePanelId::Session, PanelPlacement::Right);
    let dialog = InfoDialog::new(
        Arc::clone(&app.ui_state.theme),
        InfoType::Logs,
        vec!["Notification history remains readable".into()],
    );
    assert!(app.focus_manager.push(Box::new(dialog)));
    app.ui_state.dialog = Dialog::Logs;

    let rows = render_app(&mut app, 150, 45);
    let dialog_area = app.dialog_area.expect("the logs modal is painted");
    let panel_area = app
        .frame_plan
        .panels
        .right
        .expect("the right panel is occupied");
    let overlaps = dialog_area.x < panel_area.x + panel_area.width
        && panel_area.x < dialog_area.x + dialog_area.width
        && dialog_area.y < panel_area.y + panel_area.height
        && panel_area.y < dialog_area.y + dialog_area.height;
    assert!(
        !overlaps,
        "notification history must not paint into the sidebar: dialog={dialog_area:?}, panel={panel_area:?}"
    );
    assert!(
        rows.concat().contains("Notification history"),
        "the log row remains visible: {rows:#?}"
    );
}

#[test]
fn task_error_and_footer_fit_the_inner_width_at_150x45() {
    let error = format!(
        "work order could not be resumed; retained detail {} REJECTION-END",
        "x".repeat(110)
    );
    let footer = "j/k move · J/K reorder · Enter open · d detail · r refresh · x cancel · u resume · t trigger setup · T rotate · X revoke · e trigger refresh · Esc close";
    let mut app = App::new_for_testing("/tmp".into());
    let mut dialog = TaskViewDialog::new("project-1".into());
    dialog.set_snapshot(TaskViewSnapshot {
        project_id: "project-1".into(),
        summary_line: "task summary".into(),
        error: Some(error.clone()),
        ..TaskViewSnapshot::default()
    });
    assert!(app.focus_manager.push(Box::new(dialog)));
    app.ui_state.dialog = Dialog::TaskView;

    let rows = render_app(&mut app, 150, 45);
    let dialog_area = app.dialog_area.expect("the task view is mounted");
    let rendered = rows
        .iter()
        .skip(dialog_area.y as usize)
        .take(dialog_area.height as usize)
        .flat_map(|row| {
            row.chars()
                .skip(dialog_area.x as usize)
                .take(dialog_area.width as usize)
        })
        .filter(|ch| !ch.is_whitespace() && !"┌┐└┘─│".contains(*ch))
        .collect::<String>();
    let compact = |text: &str| {
        text.chars()
            .filter(|ch| !ch.is_whitespace())
            .collect::<String>()
    };
    assert!(
        rendered.contains(&compact(&format!("Error: {error}"))),
        "the complete wrapped error must be visible: {rows:#?}"
    );
    // Item-wise, because the footer wraps by whole verbs: a row break drops the
    // separator it broke at, so a contiguous-substring check would fail on a
    // footer that is entirely present. Every verb must still be on screen.
    for item in footer.split(" · ") {
        assert!(
            rendered.contains(&compact(item)),
            "every footer verb must be visible; {item:?} is missing: {rows:#?}"
        );
    }
}
