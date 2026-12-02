//! `/agents`: the box and the panel are one widget.
//!
//! Regression history. `Agents` used to be a *bespoke* panel that *also* got a
//! hosted placeholder, so `materialize_hosted_panel` read the placeholder as
//! "an unloaded box", called `open_panel_box`, which called `select_panel`,
//! which called `materialize_hosted_panel`: pressing Enter on `/agents`
//! overflowed the stack and aborted the process.
//!
//! The first fix made the two predicates agree. This milestone removes the
//! second implementation instead — `Agents` is a **hosted** panel whose widget
//! is the `/agents` box itself — so there is no bespoke `AgentsPanel` left for
//! anything to disagree with. These drive the real key path (`/`, the
//! characters, Enter) because the recursion started at submit time.

use codegg_tui::app::App;
use codegg_tui::components::component::DialogType;
use codegg_tui::panels::SidePanelId;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent {
        code,
        modifiers,
        kind: KeyEventKind::Press,
        state: KeyEventState::NONE,
    }
}

fn type_command(app: &mut App, command: &str) {
    for ch in command.chars() {
        app.on_key(key(KeyCode::Char(ch), KeyModifiers::NONE));
    }
    app.on_key(key(KeyCode::Enter, KeyModifiers::NONE));
}

/// Bare `/agents` pops out a **box**; it does not take the column, and it does
/// not select an agent (M004 I1).
#[test]
fn bare_agents_opens_the_agents_box() {
    let mut app = App::new_for_testing(std::env::temp_dir().to_string_lossy().to_string());
    let agent_before = app.agent_state.current_agent;
    type_command(&mut app, "/agents");
    assert_eq!(
        app.focus_manager.active_dialog_type(),
        DialogType::Agents,
        "bare /agents manages agents, so it must pop out the agents box"
    );
    assert!(
        !app.panel_host.is_focused(),
        "a box is modal: it must not hand the keyboard to the column"
    );
    assert_eq!(
        app.agent_state.current_agent, agent_before,
        "opening the management surface must not select an agent"
    );
}

// **Removed as vacuous.** This test used to assert that `/agents` and `/agent`
// open the same surface. It could not fail.
//
// Both spellings resolve through the completion popup: `handle_command_key`
// prefers `completion_rows()[completion_sel].label` over the raw query, and
// "agent" ranks `/agents` above `/agent`, so **both executed the same command**
// and the assertion compared a value with itself. Repointing bare `/agents` at
// `Dialog::Help` left it green.
//
// It is deleted rather than rewritten here. The assertion that *should* exist —
// that `/agent <name>` changes the selected agent — is not C003's to settle:
// it is a different command (`B::AgentSelect`), and driving it from an
// integration test runs into completion-popup routing that is a product
// question rather than a missing assertion. See
// `plans/closure/tui-subagent-and-job-visibility-convergence/006-status.md` §7.

/// Selecting the Agents *panel* is still a real thing; it just lives on the
/// panel manager now. The panel is hosted, so selecting it adopts the box.
#[test]
fn the_panel_manager_still_loads_and_focuses_the_agents_panel() {
    let mut app = App::new_for_testing(std::env::temp_dir().to_string_lossy().to_string());
    type_command(&mut app, "/panels");
    assert_eq!(
        app.focus_manager.active_dialog_type(),
        DialogType::PanelManager,
        "/panels is where panel placement is answered"
    );
    app.on_key(key(KeyCode::Char('A'), KeyModifiers::SHIFT));
    let steps = SidePanelId::Agents
        .index()
        .saturating_sub(app.panel_host.active().index());
    for _ in 0..steps {
        app.on_key(key(KeyCode::Char('j'), KeyModifiers::NONE));
    }
    app.on_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(
        app.panel_host.active(),
        SidePanelId::Agents,
        "the manager must still be able to select the management panel"
    );
}

/// `Shift+L` docks the box into the column instead of discarding it. The whole
/// point of one widget on two surfaces: the gesture *moves* the list, so the
/// cursor and any pending question travel with it.
#[test]
fn shift_l_moves_the_agents_box_into_the_column() {
    let mut app = App::new_for_testing(std::env::temp_dir().to_string_lossy().to_string());
    type_command(&mut app, "/agents");
    assert_eq!(
        app.focus_manager.active_dialog_type(),
        DialogType::Agents,
        "the gesture needs a box to move"
    );
    app.on_key(key(KeyCode::Char('L'), KeyModifiers::SHIFT));
    assert_eq!(
        app.focus_manager.active_dialog_type(),
        DialogType::None,
        "docking moves the box: it must not stay mounted as well"
    );
    assert_eq!(
        app.panel_host.active(),
        SidePanelId::Agents,
        "the box lands in the agents panel"
    );
    assert!(
        app.panel_host.is_focused(),
        "the panel that received the box takes the keyboard"
    );
}

/// must never go back to being bespoke: the box and the panel are one widget,
/// so a second implementation is exactly what recursed the first time.
#[test]
fn no_bespoke_panel_reads_as_an_unloaded_hosted_one() {
    use codegg_tui::panels::SidePanelId as P;
    let app = App::new_for_testing(std::env::temp_dir().to_string_lossy().to_string());
    for panel in [P::Session, P::Chat, P::Terminal, P::Help] {
        assert!(panel.is_bespoke(), "{panel:?} is one of the bespoke panels");
        assert_eq!(
            app.panel_host.hosted_panel_has_content(panel),
            None,
            "{panel:?} must have no hosted placeholder: `Some(false)` sends \
             materialize_hosted_panel into open_panel_box and straight back"
        );
    }
    assert!(
        !P::Agents.is_bespoke(),
        "Agents is hosted: the panel adopts the `/agents` box rather than \
         rebuilding a second list beside it"
    );
}
