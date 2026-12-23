//! The terminal panel states why it is empty instead of naming a key the
//! workspace cannot honour. The retired hint is quoted so the assertion is
//! about that text, not about any wording.

use std::sync::Arc;

use codegg::core::CoreClient;
use codegg::error::AppError;
use codegg::protocol::core::{CoreEvent, CoreRequest, CoreResponse, EventEnvelope};
use codegg_tui::app::App;
use codegg_tui::input::InputMode;
use codegg_tui::panels::{PanelPlacement, SidePanelId};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::Terminal;

struct PendingClient;

#[async_trait::async_trait]
impl CoreClient for PendingClient {
    async fn request(
        &self,
        _request: codegg::protocol::core::RequestEnvelope<CoreRequest>,
    ) -> Result<CoreResponse, AppError> {
        std::future::pending().await
    }

    fn subscribe(&self) -> tokio::sync::mpsc::Receiver<EventEnvelope<CoreEvent>> {
        let (_tx, rx) = tokio::sync::mpsc::channel(1);
        rx
    }
}

fn test_app() -> App {
    let mut app = App::new_for_testing("/tmp/terminal-absence".into());
    app.project_tabs.set_active_identities(
        Some("project-terminal-absence".into()),
        Some("workspace-terminal-absence".into()),
        None,
    );
    app.set_core_client(Arc::new(PendingClient));
    let (tx, rx) = tokio::sync::mpsc::channel(4);
    app.tui_cmd_tx = Some(tx);
    app.tui_cmd_rx = Some(rx);
    app
}

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(code, modifiers)
}

fn select_terminal_panel(app: &mut App) {
    app.ui_state.input_mode = InputMode::Normal;
    app.on_key(key(KeyCode::Char('S'), KeyModifiers::SHIFT));
    for _ in 0..=SidePanelId::ALL.len() {
        app.on_key(key(KeyCode::Char('k'), KeyModifiers::NONE));
    }
    for _ in 0..SidePanelId::Terminal.index() {
        app.on_key(key(KeyCode::Char('j'), KeyModifiers::NONE));
    }
    app.on_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(
        app.panel_host.active(),
        SidePanelId::Terminal,
        "the terminal panel must be selected before its loading copy is checked"
    );
}

fn render(app: &mut App, width: u16, height: u16) -> Buffer {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test terminal");
    terminal.draw(|frame| app.render(frame)).expect("draw");
    terminal.backend().buffer().clone()
}

fn panel_column_text(app: &App, buffer: &Buffer) -> String {
    let Some((_, area)) = app
        .panel_areas
        .iter()
        .find(|(placement, _)| *placement == app.panel_host.placement())
        .copied()
    else {
        return String::new();
    };
    (area.y..area.y + area.height)
        .map(|y| {
            (area.x..area.x + area.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The panel's copy read as text: border glyphs and the whitespace a narrow
/// panel introduces are removed, so wording does not depend on column count.
fn panel_copy(layout: &str) -> String {
    layout
        .chars()
        .filter(|c| !matches!(c, '│' | '┌' | '┐' | '└' | '┘' | '─'))
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The retired hint, from the pre-corrective panel body.
const RETIRED_HINT: &str = "press i for a shell";

/// Progress shown while a visible panel's asynchronous shell create is pending.
const STARTING_REASON: &str = "Starting terminal for this project";

/// Honest project state when no create is in flight.
const IDLE_REASON: &str = "No terminal process is running for this project";

/// Copy forbidden for the terminal panel's empty state.
const FORBIDDEN_ABSENCE_COPY: &str = "not attached to this workspace";

/// A visible terminal announces asynchronous startup, and an idle terminal
/// describes its project state without claiming an attachment is missing.
#[tokio::test(flavor = "current_thread")]
async fn a_terminal_starting_or_idle_uses_project_state_copy() {
    let mut app = test_app();
    app.ui_state.input_mode = InputMode::Normal;
    app.panel_host
        .dock(SidePanelId::Terminal, PanelPlacement::Right);
    select_terminal_panel(&mut app);

    let starting_buffer = render(&mut app, 240, 45);
    let starting_layout = panel_column_text(&app, &starting_buffer);
    let starting = panel_copy(&starting_layout);
    assert!(
        starting.contains(STARTING_REASON),
        "a pending shell create renders progress; expected {STARTING_REASON:?}; body={starting_layout:?}"
    );
    assert!(
        !starting.contains(RETIRED_HINT),
        "the panel body must not advertise a command it cannot honour; body={starting_layout:?}"
    );
    assert!(
        !starting.contains(FORBIDDEN_ABSENCE_COPY),
        "starting must not be presented as an unattached workspace: {starting_layout:?}"
    );

    let mut idle_app = test_app();
    idle_app
        .panel_host
        .dock(SidePanelId::Terminal, PanelPlacement::Right);
    let idle_buffer = render(&mut idle_app, 240, 45);
    let idle_layout = panel_column_text(&idle_app, &idle_buffer);
    let idle = panel_copy(&idle_layout);
    assert!(
        idle.contains(IDLE_REASON),
        "the idle panel describes its project state; expected {IDLE_REASON:?}; body={idle_layout:?}"
    );
    assert!(
        !idle.contains(FORBIDDEN_ABSENCE_COPY),
        "the idle panel must not claim a workspace attachment is missing: {idle_layout:?}"
    );
}
