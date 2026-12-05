//! The terminal panel states why it is empty instead of naming a key the
//! workspace cannot honour. The retired hint is quoted so the assertion is
//! about that text, not about any wording.

use std::sync::Arc;

use codegg::core::CoreClient;
use codegg::error::AppError;
use codegg::protocol::core::{
    CoreEvent, CoreRequest, CoreResponse, EventEnvelope, RequestEnvelope,
};
use codegg_tui::input::InputMode;
use codegg_tui::panels::{PanelPlacement, SidePanelId};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::Terminal;

/// The retired hint, from the pre-corrective panel body.
const RETIRED_HINT: &str = "press i for a shell";

/// The reason the panel states instead.
const TRUTHFUL_REASON: &str = "no terminal attached to this workspace";

/// Project bound by the active tab.
const PROJECT: &str = "project-a";

struct NullClient;

#[async_trait::async_trait]
impl CoreClient for NullClient {
    async fn request(
        &self,
        _request: RequestEnvelope<CoreRequest>,
    ) -> Result<CoreResponse, AppError> {
        Err(AppError::Tui("no daemon in panel tests".to_string()))
    }

    fn subscribe(&self) -> tokio::sync::mpsc::Receiver<EventEnvelope<CoreEvent>> {
        let (_tx, rx) = tokio::sync::mpsc::channel(1);
        rx
    }
}

/// An app with one bound project tab: a panel resolves its workspace from the
/// active tab, never the process cwd, so a tab-less app would render nothing.
fn test_app() -> codegg_tui::app::App {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    std::fs::create_dir_all(&root).unwrap();

    let mut app = codegg_tui::app::App::new_for_testing(root.display().to_string());
    app.project_tabs = codegg_tui::app::state::ProjectTabs::new();
    let mut tab = codegg_tui::app::state::ProjectTabState::empty(
        codegg_tui::app::state::ProjectTabId::new(),
        "Alpha".to_string(),
    );
    tab.project_id = Some(PROJECT.to_string());
    tab.workspace_id = Some("workspace-a".to_string());
    tab.workspace_root = Some(root);
    app.project_tabs.add_tab(tab);
    let first = app.project_tabs.ordered()[0].tab_id.clone();
    app.project_tabs.set_active(&first);

    app.set_core_client(Arc::new(NullClient));
    let (tx, _rx) = tokio::sync::mpsc::channel(32);
    app.tui_cmd_tx = Some(tx);
    app
}

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent {
        code,
        modifiers,
        kind: KeyEventKind::Press,
        state: KeyEventState::NONE,
    }
}

/// Render `app` and return the buffer so assertions read real cells.
fn render(app: &mut codegg_tui::app::App, width: u16, height: u16) -> Buffer {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test terminal");
    terminal.draw(|frame| app.render(frame)).expect("draw");
    terminal.backend().buffer().clone()
}

/// The body text between the last two vertical borders of each row: that is
/// the rightmost panel column, independent of its width.
fn panel_column_text(buf: &Buffer) -> String {
    const BORDER: char = '\u{2502}';
    let mut text = String::new();
    for y in 0..buf.area.height {
        let row: Vec<char> = (0..buf.area.width)
            .flat_map(|x| buf[(x, y)].symbol().chars())
            .collect();
        let Some(last) = row.iter().rposition(|c| *c == BORDER) else {
            continue;
        };
        let Some(prev) = row[..last].iter().rposition(|c| *c == BORDER) else {
            continue;
        };
        let body: String = row[prev + 1..last].iter().collect();
        let body = body.trim();
        if body.is_empty() {
            continue;
        }
        text.push_str(body);
        text.push(' ');
    }
    text
}

/// A terminal with no attachment states the reason, not a command.
#[tokio::test(flavor = "current_thread")]
async fn a_terminal_with_no_attachment_states_the_reason_not_a_command() {
    let mut app = test_app();
    app.ui_state.input_mode = InputMode::Normal;
    app.panel_host
        .dock(SidePanelId::Terminal, PanelPlacement::Right);
    // Cycle to Terminal; bounded by the docked panel count, not a fixed count.
    let mut presses = 0;
    while app.panel_host.active() != SidePanelId::Terminal && presses < 16 {
        app.on_key(key(KeyCode::Down, KeyModifiers::SHIFT));
        presses += 1;
    }
    assert_eq!(
        app.panel_host.active(),
        SidePanelId::Terminal,
        "the terminal panel must be the one under test"
    );

    let body = panel_column_text(&render(&mut app, 240, 45));

    assert!(
        !body.contains(RETIRED_HINT),
        "the panel body must not advertise a command it cannot honour; \
         it still says {RETIRED_HINT:?}; the body was {body:?}"
    );
    assert!(
        body.contains(TRUTHFUL_REASON),
        "the panel must state why it is empty; expected {TRUTHFUL_REASON:?}; \
         the body was {body:?}"
    );
}
