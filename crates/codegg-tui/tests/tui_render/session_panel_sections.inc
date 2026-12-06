//! The Session panel's section editor on its real key path.
//!
//! `e` on a focused Session panel opens a box that edits the panel's ordered
//! section selection: Space toggles, `J`/`K` reorder inside the selected
//! block, `Enter` commits and `Esc` restores what was opened. That contract is
//! `architecture/tui.md`'s, and the panel behind previews every gesture.
//!
//! ## Why this member exists
//!
//! The dialog's own unit tests drive `handle_key` directly. That proves the
//! gesture table but not the surface: a box that is never mounted, a title a
//! second copy of the panel paints, a refusal written to a field no row ever
//! reads, or a filter that narrows nothing would all pass there. Every
//! assertion below therefore reads **painted rows** — the box through its own
//! modal render, and the panel column through the app's real frame — and every
//! keypress goes through `App::on_key` or `App::process_msg`, never a
//! component method.
//!
//! The box is read through its own `Component::render` rather than the whole
//! frame because the panel behind it is *also* on screen and paints the same
//! section vocabulary (`Vitals`, `Git`, `Session`). Reading the frame would
//! make "the filter hid Vitals" pass on the panel's copy; reading the box makes
//! the row set the only thing measured. The modal fact itself — the box over a
//! still-painted panel — is asserted on the frame in the first test.

use codegg_tui::app::{App, Dialog, TuiMsg};
use codegg_tui::components::component::{Component, DialogType};
use codegg_tui::components::dialog_size;
use codegg_tui::components::dialogs::session_panel_sections::SessionPanelSectionsDialog;
use codegg_tui::components::session_sections::SPECS;
use codegg_tui::input::InputMode;
use codegg_tui::panels::session::SessionPanel;
use codegg_tui::panels::{PanelHints, PanelPlacement, SidePanel};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::Terminal;

/// One `J` moves Todos below Subagents in the current default selection.
const REORDERED: &str = "vitals,goal,plan,subagents,todos,jobs,mcp,skills,\
                         snippets,file-changes,tool-programs,agent-runs,convergences";

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent {
        code,
        modifiers,
        kind: KeyEventKind::Press,
        state: KeyEventState::NONE,
    }
}

fn plain(ch: char) -> KeyEvent {
    key(KeyCode::Char(ch), KeyModifiers::NONE)
}

fn test_app() -> App {
    App::new_for_testing(std::env::temp_dir().to_string_lossy().to_string())
}

/// Open the editor the way the app does, and insist it is the mounted dialog.
fn open_editor(app: &mut App) {
    app.process_msg(TuiMsg::OpenSessionPanelSections);
    assert_eq!(
        app.focus_manager.active_dialog_type(),
        DialogType::SessionPanelSections,
        "the section editor did not mount, so every assertion below would read the composer"
    );
}

fn rows_of(buffer: &Buffer) -> Vec<String> {
    (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect()
}

fn render_app(app: &mut App, width: u16, height: u16) -> Buffer {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test terminal");
    terminal
        .draw(|frame| app.render(frame))
        .expect("draw the app");
    terminal.backend().buffer().clone()
}

/// Paint the **mounted** editor at the host's clamped rect and return its rows.
///
/// The instance is the app's own, so the query, cursor and notice are the ones
/// the keystrokes produced, and the rect comes from the one size seam a modal
/// uses, so the row count measured is the row count a user sees.
fn editor_rows(app: &mut App, width: u16, height: u16) -> Vec<String> {
    let theme = std::sync::Arc::new(codegg_tui::theme::Theme::dark());
    app.focus_manager
        .with_component_mut::<SessionPanelSectionsDialog, _>(|dialog| {
            let mut terminal =
                Terminal::new(TestBackend::new(width, height)).expect("test terminal");
            terminal
                .draw(|frame| {
                    let rect =
                        dialog_size::clamp_area(dialog.preferred_area(frame.area()), frame.area());
                    dialog.render(frame, rect, &theme);
                })
                .expect("draw the section editor");
            rows_of(terminal.backend().buffer())
        })
        .expect("the section editor is not mounted")
}

/// The painted section list only: the rows that carry a checkbox and an order.
///
/// Separating them from the box's filter, notice and edge rows is what lets a
/// "the filter narrowed the list" assertion be about the list rather than about
/// a word that also appears in a hint.
fn list_rows(rows: &[String]) -> Vec<&String> {
    rows.iter().filter(|row| row.contains("] [")).collect()
}

fn panel_column(app: &mut App, width: u16, height: u16) -> String {
    let buffer = render_app(app, width, height);
    let area: Rect = app
        .sidebar_area
        .expect("the Session panel column painted no area");
    (area.y..area.y + area.height)
        .map(|y| {
            (area.x..area.x + area.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_editor_opens_as_its_own_modal_box_over_a_still_painted_panel() {
    let mut app = test_app();
    open_editor(&mut app);
    assert!(
        matches!(app.ui_state.dialog, Dialog::SessionPanelSections),
        "the editor must be the app's dialog, got {:?}",
        app.ui_state.dialog
    );
    assert_ne!(
        DialogType::SessionPanelSections,
        DialogType::StatusLine,
        "the editor must carry its own identity, not the status-line box's"
    );

    let buffer = render_app(&mut app, 150, 45);
    let frame = rows_of(&buffer).join("\n");
    assert_eq!(
        frame.matches(" Session Panel Sections ").count(),
        1,
        "the box title must paint exactly once; a docked copy would paint a second: {frame}"
    );
    assert!(
        frame.contains(" Session "),
        "the Session panel must still be painted behind the box: {frame}"
    );
    assert!(
        frame.contains(" Todos (0)"),
        "the panel body behind the box must keep painting: {frame}"
    );
    assert!(
        frame.contains("space toggle") && frame.contains("esc cancel"),
        "the box must advertise its own Normal-mode verbs: {frame}"
    );
}

#[test]
fn every_registered_section_paints_and_only_the_required_row_is_marked_required() {
    let mut app = test_app();
    open_editor(&mut app);
    let rows = editor_rows(&mut app, 100, 24);
    let list = list_rows(&rows);
    assert_eq!(
        list.len(),
        SPECS.len(),
        "every registry row must paint at 100x24: {rows:?}"
    );
    for spec in SPECS {
        assert!(
            list.iter().any(|row| row.contains(spec.label)),
            "registry row {:?} does not paint: {rows:?}",
            spec.label
        );
    }

    let marked: Vec<&&String> = list
        .iter()
        .filter(|row| row.contains(" required"))
        .collect();
    assert_eq!(
        marked.len(),
        1,
        "exactly the one required spec carries the marker: {marked:?}"
    );
    let vitals = marked[0];
    assert!(
        vitals.contains("Vitals"),
        "the required marker belongs to Vitals: {vitals:?}"
    );
    assert!(
        vitals.contains("[·]"),
        "a required row is not a toggleable checkbox: {vitals:?}"
    );
    assert!(
        vitals.contains("[ 1]"),
        "the required row is normalised to the front of the selection: {vitals:?}"
    );
}

#[test]
fn the_required_row_refuses_a_space_toggle_with_a_rendered_reason() {
    let mut app = test_app();
    open_editor(&mut app);
    let before = app.sidebar.sections().stored();

    app.on_key(plain(' '));

    let rows = editor_rows(&mut app, 100, 24);
    let text = rows.join("\n");
    assert!(
        text.contains("Vitals is required and cannot be hidden"),
        "a refused toggle must say why on screen: {text}"
    );
    assert!(
        list_rows(&rows)
            .iter()
            .any(|row| row.contains("Vitals") && row.contains("[·]")),
        "the required row must still be selected and marked: {rows:?}"
    );
    assert_eq!(
        app.sidebar.sections().stored(),
        before,
        "a refused toggle must not preview a selection change"
    );
}

#[test]
fn typing_narrows_the_list_and_esc_steps_back_to_normal_without_losing_the_query() {
    let mut app = test_app();
    open_editor(&mut app);
    let before = app.sidebar.sections().stored();

    app.on_key(plain('i'));
    let typing = editor_rows(&mut app, 100, 24).join("\n");
    assert!(
        typing.contains("INS") && typing.contains("type to filter sections"),
        "the filter must enter its typing mode: {typing}"
    );

    for ch in "git".chars() {
        app.on_key(plain(ch));
    }
    let narrowed = editor_rows(&mut app, 100, 24);
    let text = narrowed.join("\n");
    let list = list_rows(&narrowed);
    assert_eq!(
        list.len(),
        1,
        "typing `git` must narrow the list to one row: {narrowed:?}"
    );
    assert!(
        list[0].contains("Git"),
        "the surviving row must be the match: {:?}",
        list[0]
    );
    assert!(
        text.contains("search git_"),
        "the query must be on the filter row: {text}"
    );
    assert!(
        !text.contains("Vitals"),
        "a filtered-out row must not paint inside the box: {text}"
    );
    assert_eq!(
        app.sidebar.sections().stored(),
        before,
        "filtering narrows the view and never edits the selection"
    );

    app.on_key(key(KeyCode::Esc, KeyModifiers::NONE));
    assert_eq!(
        app.focus_manager.active_dialog_type(),
        DialogType::SessionPanelSections,
        "Esc in Insert is the filter's mode step, not a cancel"
    );
    let stepped = editor_rows(&mut app, 100, 24).join("\n");
    assert!(
        stepped.contains("NOR") && stepped.contains("search git_"),
        "the mode step keeps the query and the narrowed rows: {stepped}"
    );

    app.on_key(key(KeyCode::Esc, KeyModifiers::NONE));
    assert!(
        app.focus_manager.is_empty(),
        "Esc in Normal leaves the editor"
    );
    assert_eq!(
        app.sidebar.sections().stored(),
        before,
        "leaving restores the opening selection"
    );
}

#[test]
fn control_d_and_control_u_page_the_section_list() {
    let mut app = test_app();
    open_editor(&mut app);
    let first = editor_rows(&mut app, 100, 16);
    let first_list = list_rows(&first);
    assert!(
        first_list
            .first()
            .is_some_and(|row| row.contains("Vitals") && row.contains('▸')),
        "the list opens with its first row highlighted: {first:?}"
    );
    let visible_rows = first_list.len();

    app.on_key(key(KeyCode::Char('d'), KeyModifiers::CONTROL));
    let paged = editor_rows(&mut app, 100, 16);
    let paged_text = paged.join("\n");
    let paged_list = list_rows(&paged);
    assert!(
        !paged_text.contains("Vitals"),
        "Ctrl+D must move the window past the first row: {paged_text}"
    );
    assert_eq!(
        paged_list.len(),
        visible_rows,
        "the next page keeps the same rendered row capacity: {paged:?}"
    );
    assert!(
        paged_list.last().is_some_and(|row| row.contains('▸')),
        "Ctrl+D must move the highlight by one page to the bottom visible row: {paged:?}"
    );

    app.on_key(key(KeyCode::Char('u'), KeyModifiers::CONTROL));
    let back = editor_rows(&mut app, 100, 16);
    let back_list = list_rows(&back);
    assert!(
        back_list
            .first()
            .is_some_and(|row| row.contains("Vitals") && row.contains('▸')),
        "Ctrl+U must page back to the first highlighted row: {back:?}"
    );
}

#[test]
fn reordering_an_unselected_row_refuses_with_a_rendered_reason() {
    let mut app = test_app();
    open_editor(&mut app);
    app.on_key(plain('j')); // Session
    app.on_key(plain('j')); // Git
    app.on_key(plain(' ')); // hide Git, so it leaves the selected block
    assert!(
        !app.sidebar.sections().contains_id("git"),
        "the panel must preview the toggle before Enter: {:?}",
        app.sidebar.sections().stored()
    );
    let previewed = app.sidebar.sections().stored();

    app.on_key(plain('i'));
    for ch in "git".chars() {
        app.on_key(plain(ch));
    }
    app.on_key(key(KeyCode::Esc, KeyModifiers::NONE));
    app.on_key(key(KeyCode::Char('J'), KeyModifiers::SHIFT));

    let text = editor_rows(&mut app, 100, 24).join("\n");
    assert!(
        text.contains("Only selected sections can be reordered"),
        "moving an unselected row must refuse on screen: {text}"
    );
    assert_eq!(
        app.sidebar.sections().stored(),
        previewed,
        "a refused move must not reorder anything"
    );
}

#[test]
fn enter_commits_the_reordered_selection_and_the_panel_paints_the_new_order() {
    let mut app = test_app();
    open_editor(&mut app);
    // Filter to the row the gesture reorders, so the move is the assertion.
    app.on_key(plain('i'));
    for ch in "todos".chars() {
        app.on_key(plain(ch));
    }
    app.on_key(key(KeyCode::Esc, KeyModifiers::NONE));
    app.on_key(key(KeyCode::Char('J'), KeyModifiers::SHIFT));

    assert_eq!(
        app.sidebar.sections().stored(),
        "vitals,goal,plan,subagents,todos,jobs,mcp,skills,\
         snippets,file-changes,tool-programs,agent-runs,convergences",
        "the live preview must already carry the gesture's order before Enter"
    );

    app.on_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert!(
        app.focus_manager.is_empty(),
        "Enter closes the box once it has committed"
    );
    assert_eq!(
        app.sidebar.sections().stored(),
        REORDERED,
        "Enter commits the same order the preview showed"
    );

    let panel = panel_column(&mut app, 150, 45);
    let subagents = panel
        .lines()
        .position(|line| line.contains("Subagents ("))
        .unwrap_or_else(|| panic!("the Subagents header must paint as its own row: {panel:?}"));
    let todos = panel
        .lines()
        .position(|line| line.contains("Todos ("))
        .unwrap_or_else(|| panic!("the Todos header must paint as its own row: {panel:?}"));
    assert!(
        subagents < todos,
        "the committed order must be the painted order: {panel:?}"
    );
}

#[test]
fn e_in_insert_mode_stays_composer_text_and_never_opens_the_editor() {
    let mut app = test_app();
    assert!(
        app.panel_host.focus(),
        "precondition: the Session panel holds the keyboard"
    );
    app.ui_state.input_mode = InputMode::Insert;

    app.on_key(plain('e'));

    assert!(
        !app.focus_manager
            .has_dialog(DialogType::SessionPanelSections),
        "the panel does not claim Insert keys, so `e` must not open the editor"
    );
    assert_eq!(
        app.prompt_state.prompt.get_text(),
        "e",
        "`e` while composing is text for the composer"
    );
}

#[test]
fn the_focused_session_panel_hint_names_the_section_editor() {
    let panel = SessionPanel;
    let focused = PanelHints {
        focused: true,
        placement: PanelPlacement::Right,
        chat_project: None,
        input_mode: InputMode::Normal,
    };
    let hint = panel
        .composer_hints(&focused)
        .expect("a focused panel advertises its verbs");
    assert!(
        hint.contains("e sections"),
        "the hint row must name the editor's key and subject: {hint:?}"
    );

    let unfocused = PanelHints {
        focused: false,
        ..focused
    };
    assert!(
        panel.composer_hints(&unfocused).is_none(),
        "an unfocused panel advertises nothing"
    );
}

#[test]
fn e_on_the_focused_session_panel_opens_the_editor_and_never_reaches_the_composer() {
    let mut app = test_app();
    app.ui_state.input_mode = InputMode::Normal;
    assert!(
        app.panel_host.focus(),
        "precondition: the Session panel can take the keyboard"
    );

    app.on_key(plain('e'));

    assert_eq!(
        app.focus_manager.active_dialog_type(),
        DialogType::SessionPanelSections,
        "`e` on the focused panel must open the editor"
    );
    assert!(
        app.prompt_state.prompt.get_text().is_empty(),
        "the panel consumed `e`; it must never be typed into the composer: {:?}",
        app.prompt_state.prompt.get_text()
    );
}
