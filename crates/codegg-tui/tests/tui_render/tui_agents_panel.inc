//! Regression: `/agents` recursed until the stack died.
//!
//! `Agents` is a *bespoke* panel — it owns an `AgentsPanel` rather than
//! adopting a box. The hosted list excluded only Session/Chat/Terminal/Help,
//! so `Agents` got a hosted placeholder as well, and
//! `materialize_hosted_panel` read that placeholder as "an unloaded box",
//! called `open_panel_box`, which called `select_panel`, which called
//! `materialize_hosted_panel`. Pressing Enter on `/agents` overflowed the
//! stack and aborted the process.
//!
//! These drive the real key path — `/`, the characters, Enter — because the
//! recursion started at submit time, not at open time.
//!
//! Bare `/agents` is a **parent**: Enter narrows to its children rather than
//! opening a dialog. It used to open the "Send agents to panel" picker, which
//! answered a placement question the user had not asked; that picker is gone
//! and panel *placement* lives on `/panels` instead. The recursion below is
//! pinned by driving `/panels` — the entry point that now owns placement —
//! through the same `/`, characters, Enter path, with the walk computed from
//! the registry rather than hand-numbered.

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

/// Bare `/agents` is a **parent**: Enter completes the level and narrows to
/// its children, so it opens no dialog.
#[test]
fn bare_agents_narrows_to_its_children_instead_of_opening_a_dialog() {
    let mut app = App::new_for_testing(std::env::temp_dir().to_string_lossy().to_string());
    type_command(&mut app, "/agents");
    assert_eq!(
        app.focus_manager.active_dialog_type(),
        DialogType::None,
        "a parent is a navigation step, not an executable choice: /agents must \
         open no dialog"
    );
    assert_eq!(
        app.prompt_state.prompt.get_text(),
        "/agents ",
        "Enter on a parent completes the level so the child menu can open"
    );
    assert!(
        app.prompt_state.show_completions,
        "the child menu stays open for the user to choose from"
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
/// panel manager now, where every other panel selection lives. This is the
/// capability the retired picker used to be the only entry point to.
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
    assert!(
        app.panel_host.is_focused(),
        "the panel the user just selected should have the keyboard"
    );
}

/// The invariant behind the fix, stated where a future bespoke panel will
/// read it: a bespoke panel must never look like an unloaded hosted panel.
#[test]
fn no_bespoke_panel_reads_as_an_unloaded_hosted_one() {
    use codegg_tui::panels::SidePanelId as P;
    let app = App::new_for_testing(std::env::temp_dir().to_string_lossy().to_string());
    for panel in [P::Session, P::Agents, P::Chat, P::Terminal, P::Help] {
        assert!(panel.is_bespoke(), "{panel:?} is one of the bespoke panels");
        assert_eq!(
            app.panel_host.hosted_panel_has_content(panel),
            None,
            "{panel:?} must have no hosted placeholder: `Some(false)` sends \
             materialize_hosted_panel into open_panel_box and straight back"
        );
    }
}
