//! TUI layout and render regression tests.
//!
//! Uses `ratatui::backend::TestBackend` to exercise `App::render()` across
//! multiple terminal sizes and app states without requiring an interactive
//! terminal. Covers pathological content, dialog states, sidebar variants,
//! completion overlays, toasts, and component-level panic fallbacks.

use codegg::session::events::{AgentPlan, AgentPlanItem, PlanItemStatus};
use codegg::session::message::ToolStatus;
use codegg_tui::app::state::session::{ChangedFile, DiffStatsState};
use codegg_tui::app::state::WorkspaceDashboardState;
use codegg_tui::app::App;
use codegg_tui::app::{CompletionType, TodoEntry};
use codegg_tui::components::completion_overlay::{
    CompletionItem, CompletionItemKind, CompletionType as OverlayCompletionType,
};
use codegg_tui::components::component::Component;
use codegg_tui::components::dialogs::help::HelpRoute;
use codegg_tui::components::dialogs::info::{InfoDialog, InfoType};
use codegg_tui::components::messages::SearchMatch;
use codegg_tui::route::Route;
use codegg_tui::theme::Theme;
use codegg_tui::Dialog;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::Terminal;

// ---------------------------------------------------------------------------
// Terminal size matrix
// ---------------------------------------------------------------------------

const SIZES: &[(u16, u16)] = &[
    (40, 12),  // tiny
    (60, 20),  // small
    (100, 32), // normal
    (160, 40), // wide
    (100, 60), // tall
];

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Render `app` at the given dimensions and return the buffer content.
fn render_app_to_buffer(app: &mut App, width: u16, height: u16) -> Buffer {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| {
            app.render(frame);
        })
        .unwrap();
    terminal.backend().buffer().clone()
}

/// Assert that rendering succeeds (no panic) and return the buffer.
fn assert_render_ok(app: &mut App, width: u16, height: u16) -> Buffer {
    render_app_to_buffer(app, width, height)
}

/// Extract all text content from a buffer as a single string.
fn text_in_buffer(buffer: &Buffer) -> String {
    let mut text = String::new();
    for y in 0..buffer.area.height {
        for x in 0..buffer.area.width {
            let cell = &buffer[(x, y)];
            text.push(cell.symbol().chars().next().unwrap_or(' '));
        }
        text.push('\n');
    }
    text
}

/// The text of a single buffer row, for assertions about *where* something
/// was drawn rather than merely that it exists.
fn text_row(buffer: &Buffer, y: u16) -> String {
    let mut text = String::new();
    for x in 0..buffer.area.width {
        text.push(buffer[(x, y)].symbol().chars().next().unwrap_or(' '));
    }
    text
}

/// Check that a buffer contains a given substring (case-insensitive search
/// on the rendered text).
fn buffer_contains(buffer: &Buffer, needle: &str) -> bool {
    let text = text_in_buffer(buffer);
    let lower = text.to_lowercase();
    lower.contains(&needle.to_lowercase())
}

/// Create a fresh test app at the default project dir.
fn test_app() -> App {
    App::new_for_testing("/tmp".into())
}

/// Create a test app with some user/assistant messages populated.
fn app_with_messages() -> App {
    let mut app = test_app();
    app.messages_state
        .messages
        .add_user_message("Hello, world!".into(), None);
    app.messages_state
        .messages
        .add_assistant_text("Hi there! How can I help you today?".into());
    app.messages_state
        .messages
        .add_user_message("Write a function to compute fibonacci numbers".into(), None);
    app.messages_state
        .messages
        .add_assistant_text(
            "Here's a Rust implementation of fibonacci:\n\n```rust\nfn fib(n: u32) -> u32 {\n    match n {\n        0 => 0,\n        1 => 1,\n        _ => fib(n - 1) + fib(n - 2),\n    }\n}\n```\n\nThis is a simple recursive approach."
                .into(),
        );
    app
}

/// Create a test app with tool calls in various states.
fn app_with_tool_calls() -> App {
    let mut app = test_app();
    app.messages_state
        .messages
        .add_user_message("List files in the project".into(), None);

    // Pending tool call
    app.messages_state.messages.add_tool_call(
        "tc1".into(),
        "bash".into(),
        serde_json::json!({"command": "ls"}),
    );

    // Completed tool call
    app.messages_state.messages.add_tool_call(
        "tc2".into(),
        "read".into(),
        serde_json::json!({"file": "src/main.rs"}),
    );
    app.messages_state.messages.update_tool_call(
        "tc2",
        "fn main() { println!(\"hello\"); }".into(),
        ToolStatus::Completed,
        Some(150),
        Some(0),
        Some(1),
    );

    // Error tool call
    app.messages_state.messages.add_tool_call(
        "tc3".into(),
        "bash".into(),
        serde_json::json!({"command": "rm -rf /"}),
    );
    app.messages_state.messages.update_tool_call(
        "tc3",
        "Error: permission denied".into(),
        ToolStatus::Error,
        Some(50),
        Some(1),
        Some(1),
    );

    app
}

#[test]
fn info_dialog_scroll_reaches_last_line() {
    let theme = std::sync::Arc::new(Theme::dark());
    let lines: Vec<String> = (0..20).map(|i| format!("line {i}")).collect();
    let mut dialog = InfoDialog::new(theme.clone(), InfoType::Stats, lines);

    for _ in 0..20 {
        dialog.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Down,
            crossterm::event::KeyModifiers::NONE,
        ));
    }

    let backend = TestBackend::new(40, 12);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| dialog.render(frame, frame.area(), &theme))
        .unwrap();

    let text = text_in_buffer(terminal.backend().buffer());
    assert!(
        text.contains("line 19"),
        "scrolling to the end must render the final line, got:\n{text}"
    );
}

#[test]
fn completion_overlay_keeps_all_visible_rows() {
    let theme = Theme::dark();
    let mut overlay = codegg_tui::components::completion_overlay::CompletionOverlay::new();
    let items = (0..8)
        .map(|i| CompletionItem::new(format!("/item-{i}"), None))
        .collect();
    overlay.show(OverlayCompletionType::Slash, items, "/".to_string(), 0);

    let backend = TestBackend::new(50, 20);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| {
            overlay.render(frame, ratatui::layout::Rect::new(0, 10, 50, 10), &theme);
        })
        .unwrap();

    let text = text_in_buffer(terminal.backend().buffer());
    assert!(
        text.contains("/item-7"),
        "last visible completion was clipped:\n{text}"
    );
}

/// Create a test app with streaming active.
fn app_streaming() -> App {
    let mut app = test_app();
    app.streaming_active = true;
    app.messages_state
        .messages
        .add_user_message("Tell me a story".into(), None);
    app.messages_state
        .messages
        .add_assistant_text("Once upon a time".into());
    app.messages_state
        .messages
        .set_streaming_tokens(" in a land far away...".to_string());
    app
}

/// Create a test app with sidebar populated.
fn app_with_sidebar() -> App {
    let mut app = test_app();
    app.ui_state.sidebar_visible = true;

    // File changes in various diff states
    app.session_state.changed_files = vec![
        ChangedFile {
            path: "src/main.rs".into(),
            action: "modified".into(),
            diff_preview: vec!["+fn new() {}".into(), "-fn old() {}".into()],
            diff_state: DiffStatsState::Ready {
                generation: 1,
                additions: 5,
                deletions: 3,
            },
        },
        ChangedFile {
            path: "src/lib.rs".into(),
            action: "added".into(),
            diff_preview: vec![],
            diff_state: DiffStatsState::Pending { generation: 2 },
        },
        ChangedFile {
            path: "tests/integration_test_with_a_very_long_name_that_exceeds_normal_width.rs"
                .into(),
            action: "modified".into(),
            diff_preview: vec![],
            diff_state: DiffStatsState::Skipped {
                generation: 3,
                reason: "binary file",
            },
        },
        ChangedFile {
            path: "src/config.rs".into(),
            action: "modified".into(),
            diff_preview: vec![],
            diff_state: DiffStatsState::Error {
                generation: 4,
                message: "diff computation failed".into(),
            },
        },
    ];

    app.sidebar
        .set_mcp_servers(Some(codegg_protocol::core::McpServerListDto {
            servers: vec![
                codegg_protocol::core::McpServerDto {
                    name: "github".into(),
                    origin: codegg_protocol::core::McpServerOriginDto::Configured,
                    status: codegg_protocol::core::McpServerStatusDto::Connected,
                    tool_count: 3,
                },
                codegg_protocol::core::McpServerDto {
                    name: "filesystem".into(),
                    origin: codegg_protocol::core::McpServerOriginDto::Plugin {
                        plugin_id: "filesystem".into(),
                        plugin_version: "1.0.0".into(),
                    },
                    status: codegg_protocol::core::McpServerStatusDto::Error("timeout".into()),
                    tool_count: 1,
                },
            ],
            total_count: 2,
        }));

    // Git info
    app.sidebar
        .set_git_info(codegg_tui::app::state::session::GitSidebarInfo {
            branch: Some("main".into()),
            dirty: true,
            root: Some("/Users/test/project".into()),
            staged_count: 1,
            unstaged_count: 2,
            untracked_count: 0,
            conflicted_count: 0,
            ahead: Some(3),
            behind: Some(1),
            operation_state_label: None,
            available_actions: Vec::new(),
            conflicted_paths: Vec::new(),
        });

    app
}

/// Create a test app with toasts.
fn app_with_toasts() -> App {
    let mut app = test_app();
    app.messages_state
        .toasts
        .info("Build completed successfully");
    app.messages_state
        .toasts
        .warning("Low token budget remaining");
    app.messages_state
        .toasts
        .error("Connection to provider failed");
    app
}

/// Create a test app with the help dialog open.
fn app_with_help_dialog() -> App {
    let mut app = test_app();
    app.ui_state.dialog = Dialog::Help(HelpRoute::Command);
    app
}

/// Create a test app with the model dialog open.
fn app_with_model_dialog() -> App {
    let mut app = test_app();
    app.ui_state.dialog = Dialog::Model;
    app
}

/// Create a test app with the session dialog open.
fn app_with_session_dialog() -> App {
    let mut app = test_app();
    app.ui_state.dialog = Dialog::Session;
    app
}

/// Create a test app with completions visible.
fn app_with_completions() -> App {
    let mut app = test_app();
    app.prompt_state.show_completions = true;
    app.prompt_state.completion_filter = "/".into();
    app
}

/// Create a test app with a long prompt text.
fn app_with_long_prompt() -> App {
    let mut app = test_app();
    app.prompt_state
        .prompt
        .set_text("This is a very long prompt text that should wrap across multiple lines when rendered at narrow terminal widths and should not cause any rendering issues or panics".to_string());
    app
}

/// Create a test app with pathological message content.
fn app_pathological_content() -> App {
    let mut app = test_app();

    // Very long unbroken line
    let long_line: String = "A".repeat(2000);
    app.messages_state
        .messages
        .add_user_message(long_line, None);

    // Wide Unicode and emoji
    app.messages_state
        .messages
        .add_assistant_text("Unicode test: 你好世界 🌍💻🎉 αβγδε".into());

    // Combining marks
    app.messages_state.messages.add_user_message(
        "Combining: é (e + combining acute) café naïve résumé".into(),
        None,
    );

    // ANSI-looking escape text (should be rendered safely as text)
    app.messages_state.messages.add_assistant_text(
        "Escape test: \x1b[31mred text\x1b[0m and \x1b[1;32mbold green\x1b[0m".into(),
    );

    // Malformed JSON-like text
    app.messages_state.messages.add_user_message(
        "{broken json: [1, 2, 3, \"missing closing brace\"".into(),
        None,
    );

    // Empty message content
    app.messages_state
        .messages
        .add_user_message("".into(), None);

    // Tool output with large content
    app.messages_state.messages.add_tool_call(
        "big_tc".into(),
        "bash".into(),
        serde_json::json!({"command": "cat large_file.txt"}),
    );
    let big_output: String = "line of output\n".repeat(500);
    app.messages_state.messages.update_tool_call(
        "big_tc",
        big_output,
        ToolStatus::Completed,
        Some(1000),
        Some(0),
        Some(500),
    );

    app
}

// ===========================================================================
// 1. Empty / Home state
// ===========================================================================

#[test]
fn render_empty_home_state_all_sizes() {
    for &(w, h) in SIZES {
        let mut app = test_app();
        let buf = assert_render_ok(&mut app, w, h);
        // No root render error in normal state
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "unexpected render error at {w}x{h}"
        );
        if w >= 100 {
            assert!(
                buffer_contains(&buf, "/new new session · Ctrl+L change model · /help help"),
                "the home row is not painted at {w}x{h}"
            );
        }
    }
}

#[test]
fn render_empty_home_sidebar_hidden() {
    for &(w, h) in SIZES {
        let mut app = test_app();
        app.ui_state.sidebar_visible = false;
        let buf = assert_render_ok(&mut app, w, h);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "unexpected render error at {w}x{h}"
        );
    }
}

// ===========================================================================
// 2. Active session basic state
// ===========================================================================

#[test]
fn render_active_session_basic() {
    for &(w, h) in SIZES {
        let mut app = app_with_messages();
        let buf = assert_render_ok(&mut app, w, h);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "unexpected render error at {w}x{h}"
        );
    }
}

#[test]
fn render_active_session_contains_message_text() {
    let mut app = app_with_messages();
    let buf = assert_render_ok(&mut app, 100, 32);
    // The messages widget renders content; verify the buffer has substantial text
    // (exact text placement depends on word wrapping and widget internals)
    let text = text_in_buffer(&buf);
    let non_whitespace: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    assert!(
        non_whitespace.len() > 50,
        "expected substantial rendered content, got {} non-whitespace chars",
        non_whitespace.len()
    );
}

// ===========================================================================
// 3. Streaming state
// ===========================================================================

#[test]
fn render_streaming_state_all_sizes() {
    for &(w, h) in SIZES {
        let mut app = app_streaming();
        let buf = assert_render_ok(&mut app, w, h);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "unexpected render error during streaming at {w}x{h}"
        );
    }
}

// ===========================================================================
// 4. Tool-call states
// ===========================================================================

#[test]
fn render_tool_calls_all_sizes() {
    for &(w, h) in SIZES {
        let mut app = app_with_tool_calls();
        let buf = assert_render_ok(&mut app, w, h);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "unexpected render error with tool calls at {w}x{h}"
        );
    }
}

#[test]
fn render_tool_calls_contain_names() {
    let mut app = app_with_tool_calls();
    let buf = assert_render_ok(&mut app, 100, 32);
    // Verify the buffer has substantial rendered content from tool calls
    let text = text_in_buffer(&buf);
    let non_whitespace: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    assert!(
        non_whitespace.len() > 50,
        "expected substantial rendered content from tool calls, got {} non-whitespace chars",
        non_whitespace.len()
    );
}

// ===========================================================================
// 5. Sidebar states
// ===========================================================================

#[test]
fn render_sidebar_visible_all_sizes() {
    for &(w, h) in SIZES {
        let mut app = app_with_sidebar();
        let buf = assert_render_ok(&mut app, w, h);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "unexpected render error with sidebar at {w}x{h}"
        );
    }
}

#[test]
fn render_sidebar_hidden_all_sizes() {
    for &(w, h) in SIZES {
        let mut app = app_with_sidebar();
        app.ui_state.sidebar_visible = false;
        let buf = assert_render_ok(&mut app, w, h);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "unexpected render error with sidebar hidden at {w}x{h}"
        );
    }
}

#[test]
fn render_sidebar_file_changes_visible() {
    let mut app = app_with_sidebar();
    let buf = assert_render_ok(&mut app, 100, 32);
    let text = text_in_buffer(&buf);
    assert!(
        text.contains("main.rs") || text.contains("File"),
        "expected file change info in sidebar"
    );
}

#[test]
fn render_sidebar_unicode_paths() {
    let mut app = test_app();
    app.ui_state.sidebar_visible = true;
    app.session_state.changed_files = vec![ChangedFile {
        path: "src/日本語テスト.rs".into(),
        action: "modified".into(),
        diff_preview: vec![],
        diff_state: DiffStatsState::Ready {
            generation: 1,
            additions: 1,
            deletions: 0,
        },
    }];
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with Unicode paths"
    );
}

// ===========================================================================
// 6. Dialog states
// ===========================================================================

#[test]
fn render_help_dialog_all_sizes() {
    for &(w, h) in SIZES {
        let mut app = app_with_help_dialog();
        let buf = assert_render_ok(&mut app, w, h);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "unexpected render error with help dialog at {w}x{h}"
        );
    }
}

#[test]
fn render_model_dialog_all_sizes() {
    for &(w, h) in SIZES {
        let mut app = app_with_model_dialog();
        let buf = assert_render_ok(&mut app, w, h);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "unexpected render error with model dialog at {w}x{h}"
        );
    }
}

#[test]
fn render_session_dialog_all_sizes() {
    for &(w, h) in SIZES {
        let mut app = app_with_session_dialog();
        let buf = assert_render_ok(&mut app, w, h);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "unexpected render error with session dialog at {w}x{h}"
        );
    }
}

#[test]
fn render_all_dialog_variants_small_and_normal() {
    let dialogs = [
        Dialog::Help(HelpRoute::Command),
        Dialog::Model,
        Dialog::AgentsInfo,
        Dialog::Session,
        Dialog::Tree,
        Dialog::Theme,
        Dialog::Mcp,
        Dialog::Keybind,
        Dialog::Cost,
        Dialog::Usage,
        Dialog::Stats,
        Dialog::Goto,
        Dialog::Plan,
        Dialog::Confirm,
        Dialog::Review,
        Dialog::Context,
        Dialog::Connect,
        Dialog::Template,
        Dialog::Share,
        Dialog::Import,
        Dialog::Question,
        Dialog::Permission,
        Dialog::Diff,
        Dialog::ResearchBrowser,
        Dialog::SecurityReview,
        Dialog::SourcePreview,
        Dialog::ShellShow,
        Dialog::TaskList,
        Dialog::GoalShow,
        Dialog::MemoryResults,
        Dialog::DoctorReport,
    ];
    for dialog in &dialogs {
        for &(w, h) in &[(60, 20), (100, 32)] {
            let mut app = test_app();
            app.ui_state.dialog = dialog.clone();
            let buf = assert_render_ok(&mut app, w, h);
            assert!(
                !buffer_contains(&buf, "Rendering Error"),
                "unexpected render error with dialog {:?} at {w}x{h}",
                dialog
            );
        }
    }
}

// ===========================================================================
// 7. Completion overlay
// ===========================================================================

#[test]
fn render_completions_visible_all_sizes() {
    for &(w, h) in SIZES {
        let mut app = app_with_completions();
        let buf = assert_render_ok(&mut app, w, h);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "unexpected render error with completions at {w}x{h}"
        );
    }
}

#[test]
fn render_completions_tiny_terminal() {
    let mut app = app_with_completions();
    let buf = assert_render_ok(&mut app, 40, 12);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with completions on tiny terminal"
    );
}

fn assert_rendered_items_in_order(buffer: &Buffer, items: &[&str]) {
    let text = text_in_buffer(buffer);
    let positions: Vec<usize> = items
        .iter()
        .map(|item| {
            text.lines()
                .position(|line| {
                    line.split('│')
                        .any(|segment| segment.split_whitespace().next() == Some(*item))
                })
                .unwrap_or_else(|| panic!("rendered popup is missing {item}:\n{text}"))
        })
        .collect();
    assert!(
        positions.windows(2).all(|pair| pair[0] < pair[1]),
        "popup items are not alphabetically ordered: {items:?} in\n{text}"
    );
}

#[test]
fn lsp_composer_popup_narrows_through_group_levels() {
    let mut root_app = test_app();
    root_app.on_paste("/lsp ".to_string());
    assert!(root_app.prompt_state.show_completions);
    const ROOT_ROWS: [&str; 14] = [
        "cache",
        "call-neighbors",
        "capabilities",
        "context",
        "errors",
        "impact",
        "interface",
        "repair",
        "restart",
        "review",
        "root",
        "servers",
        "status",
        "stop",
    ];
    let root_frame = assert_render_ok(&mut root_app, 120, 40);
    assert_rendered_items_in_order(&root_frame, &ROOT_ROWS[..8]);

    root_app.prompt_state.completion_sel = ROOT_ROWS.len() - 1;
    let root_tail_frame = assert_render_ok(&mut root_app, 120, 40);
    assert_rendered_items_in_order(&root_tail_frame, &ROOT_ROWS[6..]);

    let mut cache_app = test_app();
    cache_app.on_paste("/lsp cache ".to_string());
    assert!(cache_app.prompt_state.show_completions);
    let cache_frame = assert_render_ok(&mut cache_app, 120, 40);
    assert_rendered_items_in_order(&cache_frame, &["clear", "status"]);
}

#[test]
fn render_outer_border_at_extreme_small_sizes() {
    // Cover widths/heights near 1 so the corner rendering math
    // (header_bottom_y, footer_bottom_y, right_x = ... - 1) does
    // not underflow when layout produces a non-empty header but
    // zero-height footer or zero-width content.
    for &(w, h) in &[(1u16, 12u16), (40, 1), (1, 1), (2, 2), (3, 3)] {
        let mut app = test_app();
        let buf = assert_render_ok(&mut app, w, h);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "unexpected render error with outer border at {w}x{h}"
        );
    }
}

// ===========================================================================
// 8. Search / timeline / toasts
// ===========================================================================

#[test]
fn render_toasts_all_sizes() {
    for &(w, h) in SIZES {
        let mut app = app_with_toasts();
        let buf = assert_render_ok(&mut app, w, h);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "unexpected render error with toasts at {w}x{h}"
        );
    }
}

#[test]
fn render_toasts_contain_text() {
    let mut app = app_with_toasts();
    let buf = assert_render_ok(&mut app, 100, 32);
    let text = text_in_buffer(&buf);
    assert!(
        text.contains("Build") || text.contains("INFO"),
        "expected toast text in buffer"
    );
}

#[test]
fn crossing_attention_toast_renders_class_phrase_and_origin_label() {
    use codegg::protocol::core::{AttentionClass, CoreEvent};

    let mut app = test_app();
    assert!(app.apply_core_event(CoreEvent::AttentionNotification {
        session_id: "foreign-session".into(),
        project_id: "project-beta".into(),
        class: AttentionClass::AgentQuestion,
        label: "Beta Project / Beta Session".into(),
    }));
    let buf = assert_render_ok(&mut app, 100, 32);
    let text = text_in_buffer(&buf);
    assert!(
        text.contains("Agent question"),
        "crossing toast must paint its class phrase:\n{text}"
    );
    assert!(
        text.contains("Beta Project / Beta Session"),
        "crossing toast must paint its origin label:\n{text}"
    );
}

/// A toast is a planned overlay; check its box from the rendered message row.
fn assert_toast_shape(buffer: &Buffer, overlay: ratatui::layout::Rect, message: &str) {
    let message_y = (overlay.y..overlay.y.saturating_add(overlay.height))
        .find(|&y| text_row(buffer, y).contains(message))
        .expect("toast message is inside its planned overlay");
    let top_y = message_y
        .checked_sub(1)
        .expect("toast has a top border row");
    let bottom_y = message_y.saturating_add(1);
    let strip_right = overlay.x.saturating_add(overlay.width);
    let left_x = (overlay.x..strip_right)
        .find(|&x| buffer[(x, top_y)].symbol() == "┌")
        .expect("toast top border has a left corner");
    let right_x = (left_x..strip_right)
        .find(|&x| buffer[(x, top_y)].symbol() == "┐")
        .expect("toast top border has a right corner");

    assert_eq!(buffer[(left_x, top_y)].symbol(), "┌", "top-left corner");
    assert_eq!(buffer[(right_x, top_y)].symbol(), "┐", "top-right corner");
    assert_eq!(
        buffer[(left_x, bottom_y)].symbol(),
        "└",
        "bottom-left corner"
    );
    assert_eq!(
        buffer[(right_x, bottom_y)].symbol(),
        "┘",
        "bottom-right corner"
    );
    assert_ne!(
        buffer[(left_x, bottom_y.saturating_add(1))].symbol(),
        "└",
        "nothing may be drawn under the bottom border"
    );
}

#[test]
fn a_toast_is_only_its_message_and_a_border() {
    let mut app = test_app();
    app.messages_state
        .toasts
        .info("Build completed successfully");
    let buf = assert_render_ok(&mut app, 100, 32);
    let text = text_in_buffer(&buf);
    assert!(
        !text.contains('█') && !text.contains('░'),
        "a toast must not draw a progress bar"
    );
    let overlay = app
        .frame_plan
        .toast
        .expect("toast claims a planned overlay");
    assert_toast_shape(&buf, overlay, "Build completed successfully");
}

#[test]
fn stacked_toasts_share_one_overlay_above_the_composer() {
    let mut app = test_app();
    app.messages_state.toasts.info("first notification");
    app.messages_state.toasts.warning("second notification");
    let buf = assert_render_ok(&mut app, 100, 32);
    let text = text_in_buffer(&buf);
    assert!(text.contains("first notification"), "first toast visible");
    assert!(text.contains("second notification"), "second toast visible");
    let overlay = app
        .frame_plan
        .toast
        .expect("the stack has a planned overlay");
    assert!(
        overlay.height < 10,
        "short stacked toasts use fewer rows than a full-screen overlay"
    );
    assert!(
        overlay.y + overlay.height <= app.frame_plan.prompt.y,
        "the stack floats over the transcript, never over the composer: overlay={overlay:?}"
    );
    assert_toast_shape(&buf, overlay, "first notification");
    assert_toast_shape(&buf, overlay, "second notification");
}

#[test]
fn toast_floats_at_the_frame_top_right_at_wide_terminal_sizes() {
    for width in [150u16, 240] {
        let mut app = test_app();
        app.ui_state.theme = std::sync::Arc::new(Theme::dark());
        app.prompt_state
            .prompt
            .set_text("composer input remains visible".to_string());
        app.messages_state.toasts.warning("launch override warning");

        let buffer = assert_render_ok(&mut app, width, 45);
        let plan = app.frame_plan;
        let viewport = plan.viewport;
        let toast = plan.toast.expect("the warning has a planned toast region");
        let prompt = plan.prompt;

        assert_eq!(
            toast.y, viewport.y,
            "{width}x45: the banner starts at the transcript's first row: toast={toast:?}, viewport={viewport:?}"
        );
        assert_eq!(
            toast.x + toast.width,
            width,
            "{width}x45: the banner is flush to the frame's right edge, over any panel column: toast={toast:?}"
        );
        assert!(
            toast.y + toast.height <= prompt.y,
            "{width}x45: toast must not cover the input prompt: toast={toast:?}, prompt={prompt:?}"
        );
        assert!(
            (toast.y..toast.y + toast.height)
                .any(|y| text_row(&buffer, y).contains("launch override warning")),
            "{width}x45: warning is painted inside its toast region"
        );

        let prompt_row = (prompt.y..prompt.y + prompt.height)
            .find(|&y| text_row(&buffer, y).contains("composer input remains visible"))
            .unwrap_or_else(|| panic!("{width}x45: dark composer input remains visible"));
        assert!(
            !text_row(&buffer, prompt_row).contains("launch override warning"),
            "{width}x45: the toast must not splice into the composer input"
        );
    }
}

#[test]
fn render_empty_toasts() {
    let mut app = test_app();
    assert!(app.messages_state.toasts.is_empty());
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with empty toasts"
    );
}

// ===========================================================================
// 9. Pathological text
// ===========================================================================

#[test]
fn render_pathological_content_all_sizes() {
    for &(w, h) in SIZES {
        let mut app = app_pathological_content();
        let buf = assert_render_ok(&mut app, w, h);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "unexpected render error with pathological content at {w}x{h}"
        );
    }
}

#[test]
fn render_long_unbroken_line() {
    let mut app = test_app();
    let long_line: String = "X".repeat(5000);
    app.messages_state
        .messages
        .add_user_message(long_line, None);
    let buf = assert_render_ok(&mut app, 40, 12);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with 5000-char line on tiny terminal"
    );
}

#[test]
fn render_wide_unicode() {
    let mut app = test_app();
    app.messages_state
        .messages
        .add_assistant_text("🇨🇳 日本語 한국어 العربية हिन्दी ไทย".into());
    let buf = assert_render_ok(&mut app, 60, 20);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with wide Unicode"
    );
}

#[test]
fn render_ansi_escape_text() {
    let mut app = test_app();
    app.messages_state.messages.add_assistant_text(
        "\x1b[31mred\x1b[0m \x1b[1;32mbold green\x1b[0m \x1b[4munderline\x1b[0m".into(),
    );
    let buf = assert_render_ok(&mut app, 60, 20);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with ANSI escape text"
    );
}

#[test]
fn render_deeply_nested_content() {
    let mut app = test_app();
    let content = "> ".repeat(200) + "deeply nested quote";
    app.messages_state.messages.add_assistant_text(content);
    let buf = assert_render_ok(&mut app, 80, 24);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with deeply nested content"
    );
}

#[test]
fn render_many_messages_scrollbar() {
    let mut app = test_app();
    for i in 0..100 {
        if i % 2 == 0 {
            app.messages_state
                .messages
                .add_user_message(format!("User message {i}"), None);
        } else {
            app.messages_state
                .messages
                .add_assistant_text(format!("Assistant response {i} with some content"));
        }
    }
    let buf = assert_render_ok(&mut app, 80, 24);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with 100 messages"
    );
}

// ===========================================================================
// 10. Long prompt text
// ===========================================================================

#[test]
fn render_long_prompt_all_sizes() {
    for &(w, h) in SIZES {
        let mut app = app_with_long_prompt();
        let buf = assert_render_ok(&mut app, w, h);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "unexpected render error with long prompt at {w}x{h}"
        );
    }
}

// ===========================================================================
// 11. Combined states
// ===========================================================================

#[test]
fn render_sidebar_with_messages_and_toasts() {
    let mut app = app_with_messages();
    app.ui_state.sidebar_visible = true;
    app.messages_state.toasts.info("Quick info");
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with combined state"
    );
}

#[test]
fn render_dialog_with_messages_and_sidebar() {
    let mut app = app_with_messages();
    app.ui_state.sidebar_visible = true;
    app.ui_state.dialog = Dialog::Help(HelpRoute::Command);
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with dialog + messages + sidebar"
    );
}

#[test]
fn render_streaming_with_sidebar_and_completions() {
    let mut app = app_streaming();
    app.ui_state.sidebar_visible = true;
    app.prompt_state.show_completions = true;
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with streaming + sidebar + completions"
    );
}

// ===========================================================================
// 12. Component fallback behavior (tested indirectly through public API)
// ===========================================================================

// Note: Direct render_component_fallback tests live in
// crates/codegg-tui/src/app/mod.rs (in-module, private access).
// These integration tests verify the public render path handles all states
// without panic and that diagnostics tracking works.

#[test]
fn render_normal_state_does_not_record_component_panics() {
    let mut app = app_with_messages();
    let initial = app.ui_state.diagnostics.component_render_panic_count;
    assert_render_ok(&mut app, 80, 24);
    assert_eq!(
        app.ui_state.diagnostics.component_render_panic_count, initial,
        "normal render should not record component panics"
    );
}

#[test]
fn render_with_dialog_does_not_record_component_panics() {
    let mut app = test_app();
    app.ui_state.dialog = Dialog::Help(HelpRoute::Command);
    let initial = app.ui_state.diagnostics.component_render_panic_count;
    assert_render_ok(&mut app, 80, 24);
    assert_eq!(
        app.ui_state.diagnostics.component_render_panic_count, initial,
        "dialog render should not record component panics"
    );
}

#[test]
fn render_with_sidebar_does_not_record_component_panics() {
    let mut app = app_with_sidebar();
    let initial = app.ui_state.diagnostics.component_render_panic_count;
    assert_render_ok(&mut app, 80, 24);
    assert_eq!(
        app.ui_state.diagnostics.component_render_panic_count, initial,
        "sidebar render should not record component panics"
    );
}

#[test]
fn render_error_renders_error_dialog() {
    let mut app = test_app();
    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| {
            app.render_error(frame, "Test error message");
        })
        .unwrap();
    let buf = terminal.backend().buffer().clone();
    let text = text_in_buffer(&buf);
    assert!(
        text.contains("Error") || text.contains("error"),
        "expected error title"
    );
    assert!(
        text.contains("Test error message"),
        "expected error message text"
    );
    assert!(text.contains("Press"), "expected retry/quit hint");
}

// ===========================================================================
// 13. Diagnostics tracking
// ===========================================================================

#[test]
fn diagnostics_record_component_panic() {
    let mut app = test_app();
    assert_eq!(app.ui_state.diagnostics.component_render_panic_count, 0);

    app.ui_state
        .diagnostics
        .record_component_render_panic("messages");
    assert_eq!(app.ui_state.diagnostics.component_render_panic_count, 1);
    assert_eq!(
        app.ui_state
            .diagnostics
            .recent_component_render_panics
            .len(),
        1
    );
    assert_eq!(
        app.ui_state.diagnostics.recent_component_render_panics[0].component,
        "messages"
    );
}

#[test]
fn diagnostics_multiple_panics_tracked() {
    let mut app = test_app();
    for component in &["messages", "sidebar", "dialog", "completions", "timeline"] {
        app.ui_state
            .diagnostics
            .record_component_render_panic(component);
    }
    assert_eq!(app.ui_state.diagnostics.component_render_panic_count, 5);
    assert_eq!(
        app.ui_state
            .diagnostics
            .recent_component_render_panics
            .len(),
        5
    );
}

#[test]
fn diagnostics_ring_buffer_caps_at_limit() {
    let mut app = test_app();
    for i in 0..20 {
        app.ui_state
            .diagnostics
            .record_component_render_panic(match i % 3 {
                0 => "messages",
                1 => "sidebar",
                _ => "dialog",
            });
    }
    assert_eq!(app.ui_state.diagnostics.component_render_panic_count, 20);
    // Ring buffer is capped at 8
    assert!(
        app.ui_state
            .diagnostics
            .recent_component_render_panics
            .len()
            <= 8
    );
}

#[test]
fn diagnostics_summary_includes_component_panics() {
    let mut app = test_app();
    app.ui_state
        .diagnostics
        .record_component_render_panic("messages");
    app.ui_state
        .diagnostics
        .record_component_render_panic("sidebar");
    let summary = app.ui_state.diagnostics.summary();
    assert!(summary.contains("Component panics: 2"));
}

// ===========================================================================
// 14. Edge cases
// ===========================================================================

#[test]
fn render_zero_width_not_panic() {
    // Very small terminal - should not panic even if layout breaks.
    // render() has component-level catch_unwind so this should be safe.
    let mut app = test_app();
    let _buf = assert_render_ok(&mut app, 10, 5);
}

#[test]
fn render_with_all_dialog_states_closed() {
    let mut app = test_app();
    app.ui_state.dialog = Dialog::None;
    let buf = assert_render_ok(&mut app, 80, 24);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with dialog closed"
    );
}

#[test]
fn render_empty_session_no_messages() {
    let mut app = test_app();
    app.messages_state.messages.clear();
    let buf = assert_render_ok(&mut app, 80, 24);
    let text = text_in_buffer(&buf);
    // Empty messages widget shows placeholder
    assert!(
        text.contains("No messages") || text.contains("Type"),
        "expected empty state placeholder text"
    );
}

#[test]
fn render_sidebar_only_no_messages() {
    let mut app = test_app();
    app.ui_state.sidebar_visible = true;
    app.messages_state.messages.clear();
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with sidebar and no messages"
    );
}

// ===========================================================================
// 15. Multiple rapid renders (stability)
// ===========================================================================

#[test]
fn render_multiple_times_same_state() {
    let mut app = app_with_messages();
    for i in 0..10 {
        let buf = assert_render_ok(&mut app, 80, 24);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "unexpected render error on iteration {i}"
        );
    }
}

#[test]
fn render_interleaved_sizes() {
    let mut app = app_with_messages();
    let sizes = [(40, 12), (100, 32), (60, 20), (160, 40), (80, 24)];
    for (i, &(w, h)) in sizes.iter().enumerate() {
        let buf = assert_render_ok(&mut app, w, h);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "unexpected render error on iteration {i} at {w}x{h}"
        );
    }
}

// ===========================================================================
// 16. Sidebar with various file change states
// ===========================================================================

#[test]
fn render_sidebar_all_diff_states() {
    let mut app = test_app();
    app.ui_state.sidebar_visible = true;
    app.session_state.changed_files = vec![
        ChangedFile {
            path: "pending.rs".into(),
            action: "modified".into(),
            diff_preview: vec![],
            diff_state: DiffStatsState::Pending { generation: 1 },
        },
        ChangedFile {
            path: "ready.rs".into(),
            action: "added".into(),
            diff_preview: vec!["+new line".into()],
            diff_state: DiffStatsState::Ready {
                generation: 2,
                additions: 10,
                deletions: 5,
            },
        },
        ChangedFile {
            path: "skipped.rs".into(),
            action: "modified".into(),
            diff_preview: vec![],
            diff_state: DiffStatsState::Skipped {
                generation: 3,
                reason: "binary",
            },
        },
        ChangedFile {
            path: "errored.rs".into(),
            action: "modified".into(),
            diff_preview: vec![],
            diff_state: DiffStatsState::Error {
                generation: 4,
                message: "failed".into(),
            },
        },
    ];
    for &(w, h) in SIZES {
        let buf = assert_render_ok(&mut app, w, h);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "unexpected render error with all diff states at {w}x{h}"
        );
    }
}

// ===========================================================================
// 17. Shell cell rendering
// ===========================================================================

#[test]
fn render_shell_cells_in_messages() {
    let mut app = test_app();
    app.messages_state
        .messages
        .add_user_message("Run a command".into(), None);
    app.messages_state
        .messages
        .add_shell_cell(1, "ls -la", "/tmp");
    // ShellCell needs update to have content
    let buf = assert_render_ok(&mut app, 80, 24);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with shell cells"
    );
}

// ===========================================================================
// 18. Reasoning / thinking content
// ===========================================================================

#[test]
fn render_thinking_content() {
    let mut app = test_app();
    app.messages_state
        .messages
        .add_user_message("Explain this code".into(), None);
    app.messages_state
        .messages
        .add_reasoning("Let me analyze the code structure first...".into());
    app.messages_state
        .messages
        .add_assistant_text("Here is my analysis of the code.".into());
    let buf = assert_render_ok(&mut app, 80, 24);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with thinking content"
    );
}

// ===========================================================================
// 19. Model dialog with content
// ===========================================================================

#[test]
fn render_model_dialog_populated() {
    let mut app = test_app();
    app.ui_state.dialog = Dialog::Model;
    app.dialog_state.model_dialog.set_models(vec![
        "openai/gpt-4o".into(),
        "anthropic/claude-sonnet-4-20250514".into(),
        "google/gemini-2.5-pro".into(),
    ]);
    app.dialog_state.model_dialog.set_current("openai/gpt-4o");
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with populated model dialog"
    );
}

// ===========================================================================
// 20. Agent management (the selector is deleted)
// ===========================================================================

/// The agent **selector** is deleted, so `DialogType::Agent`
/// survives only as the type token shared by the Agents panel and the `/agents
/// show` report — which must still render, or the box dies a frame after it opens.
#[test]
fn the_agents_report_renders_without_a_selector() {
    let mut app = test_app();
    app.ui_state.dialog = Dialog::AgentsInfo;
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "the /agents report must render; the selector it replaced is gone"
    );
}

// ===========================================================================
// 21. Panic injection mechanism
// ===========================================================================

#[test]
fn panic_injection_messages_increments_diagnostics_and_shows_fallback() {
    let mut app = app_with_messages();
    app.render_panic_injection.messages = true;
    let initial = app.ui_state.diagnostics.component_render_panic_count;
    let buf = assert_render_ok(&mut app, 100, 32);
    assert_eq!(
        app.ui_state.diagnostics.component_render_panic_count,
        initial + 1,
        "messages panic injection should increment component_render_panic_count"
    );
    assert!(
        buffer_contains(&buf, "Messages render error"),
        "expected messages fallback text in buffer"
    );
}

#[test]
fn panic_injection_messages_root_panic_count_unchanged() {
    let mut app = app_with_messages();
    app.render_panic_injection.messages = true;
    let initial_root = app.ui_state.render_panic_count;
    assert_render_ok(&mut app, 100, 32);
    assert_eq!(
        app.ui_state.render_panic_count, initial_root,
        "component panic should NOT increment root render_panic_count"
    );
}

#[test]
fn panic_injection_sidebar_increments_diagnostics_and_shows_fallback() {
    let mut app = app_with_sidebar();
    app.render_panic_injection.sidebar = true;
    let initial = app.ui_state.diagnostics.component_render_panic_count;
    let buf = assert_render_ok(&mut app, 100, 32);
    assert_eq!(
        app.ui_state.diagnostics.component_render_panic_count,
        initial + 1,
        "sidebar panic injection should increment component_render_panic_count"
    );
    assert!(
        buffer_contains(&buf, "Sidebar unavailable"),
        "expected sidebar fallback text in buffer"
    );
}

#[test]
fn panic_injection_dialog_closes_dialog() {
    let mut app = test_app();
    app.open_dialog(Dialog::Help(HelpRoute::Command));
    app.render_panic_injection.dialog = true;
    let initial = app.ui_state.diagnostics.component_render_panic_count;
    assert_render_ok(&mut app, 100, 32);
    assert_eq!(
        app.ui_state.diagnostics.component_render_panic_count,
        initial + 1,
        "dialog panic injection should increment component_render_panic_count"
    );
    assert_eq!(
        app.ui_state.dialog,
        Dialog::None,
        "dialog panic should close the dialog to Dialog::None"
    );
    assert!(
        app.focus_manager.is_empty(),
        "dialog panic should clear stale focus_manager entries"
    );
}

#[test]
fn panic_injection_completions_hides_completions() {
    let mut app = app_with_completions();
    app.render_panic_injection.completions = true;
    let initial = app.ui_state.diagnostics.component_render_panic_count;
    assert_render_ok(&mut app, 100, 32);
    assert_eq!(
        app.ui_state.diagnostics.component_render_panic_count,
        initial + 1,
        "completions panic injection should increment component_render_panic_count"
    );
    assert!(
        !app.prompt_state.show_completions,
        "completions panic should hide completions"
    );
}

#[test]
fn panic_injection_timeline_hides_timeline() {
    let mut app = test_app();
    app.ui_state.timeline_visible = true;
    app.render_panic_injection.timeline = true;
    let initial = app.ui_state.diagnostics.component_render_panic_count;
    assert_render_ok(&mut app, 100, 32);
    assert_eq!(
        app.ui_state.diagnostics.component_render_panic_count,
        initial + 1,
        "timeline panic injection should increment component_render_panic_count"
    );
    assert!(
        !app.ui_state.timeline_visible,
        "timeline panic should hide timeline"
    );
}

#[test]
fn panic_injection_multiple_components_in_single_render() {
    let mut app = app_with_sidebar();
    app.open_dialog(Dialog::Help(HelpRoute::Command));
    app.prompt_state.show_completions = true;
    app.ui_state.timeline_visible = true;
    app.render_panic_injection.messages = true;
    app.render_panic_injection.sidebar = true;
    app.render_panic_injection.dialog = true;
    app.render_panic_injection.completions = true;
    app.render_panic_injection.timeline = true;
    let initial = app.ui_state.diagnostics.component_render_panic_count;
    let buf = assert_render_ok(&mut app, 100, 32);
    assert_eq!(
        app.ui_state.diagnostics.component_render_panic_count,
        initial + 5,
        "all five panic injections should each increment component_render_panic_count"
    );
    assert!(
        buffer_contains(&buf, "Messages render error"),
        "expected messages fallback text"
    );
    assert_eq!(app.ui_state.dialog, Dialog::None, "dialog should be closed");
    assert!(
        !app.prompt_state.show_completions,
        "completions should be hidden"
    );
    assert!(!app.ui_state.timeline_visible, "timeline should be hidden");
}

#[test]
fn panic_injection_messages_at_tiny_terminal() {
    let mut app = app_with_messages();
    app.render_panic_injection.messages = true;
    let buf = assert_render_ok(&mut app, 40, 12);
    assert!(
        buffer_contains(&buf, "Messages render error"),
        "expected fallback text at tiny terminal size"
    );
}

#[test]
fn panic_injection_sidebar_at_small_terminal() {
    let mut app = app_with_sidebar();
    app.render_panic_injection.sidebar = true;
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        buffer_contains(&buf, "Sidebar unavailable"),
        "expected sidebar fallback at 100x32 terminal"
    );
}

// ===========================================================================
// 22. Additional targeted dialog tests
// ===========================================================================

#[test]
fn render_tree_dialog() {
    let mut app = test_app();
    app.ui_state.dialog = Dialog::Tree;
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with tree dialog"
    );
}

#[test]
fn render_question_dialog() {
    let mut app = test_app();
    app.ui_state.dialog = Dialog::Question;
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with question dialog"
    );
}

#[test]
fn render_permission_dialog() {
    let mut app = test_app();
    app.ui_state.dialog = Dialog::Permission;
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with permission dialog"
    );
}

#[test]
fn render_import_dialog() {
    let mut app = test_app();
    app.ui_state.dialog = Dialog::Import;
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with import dialog"
    );
}

#[test]
fn render_share_dialog() {
    let mut app = test_app();
    app.ui_state.dialog = Dialog::Share;
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with share dialog"
    );
}

#[test]
fn render_shell_show_dialog() {
    let mut app = test_app();
    app.ui_state.dialog = Dialog::ShellShow;
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with shell show dialog"
    );
}

#[test]
fn render_research_browser_dialog() {
    let mut app = test_app();
    app.ui_state.dialog = Dialog::ResearchBrowser;
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with research browser dialog"
    );
}

#[test]
fn render_security_review_dialog() {
    let mut app = test_app();
    app.ui_state.dialog = Dialog::SecurityReview;
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with security review dialog"
    );
}

#[test]
fn render_template_dialog() {
    let mut app = test_app();
    app.ui_state.dialog = Dialog::Template;
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with template dialog"
    );
}

#[test]
fn render_diff_dialog() {
    let mut app = test_app();
    app.ui_state.dialog = Dialog::Diff;
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with diff dialog"
    );
}

#[test]
fn render_policy_selector() {
    use codegg_tui::commands::policy::open_policy_selector;

    let mut app = test_app();
    open_policy_selector(
        &mut app,
        codegg_tui::components::dialogs::policy_selector::PolicySelectorKind::Approval,
    );
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with the approval selector"
    );
    // The strong option must be visible, not just reachable by argument.
    assert!(
        buffer_contains(&buf, "yolo"),
        "the selector must show every mode including yolo"
    );
}

#[test]
fn render_new_dialogs_at_small_size() {
    let new_dialogs = [
        Dialog::Template,
        Dialog::Share,
        Dialog::Import,
        Dialog::Question,
        Dialog::Permission,
        Dialog::Diff,
        Dialog::ResearchBrowser,
        Dialog::SecurityReview,
        Dialog::SourcePreview,
        Dialog::ShellShow,
        Dialog::TaskList,
        Dialog::GoalShow,
        Dialog::MemoryResults,
        Dialog::DoctorReport,
    ];
    for dialog in &new_dialogs {
        let mut app = test_app();
        app.ui_state.dialog = dialog.clone();
        let buf = assert_render_ok(&mut app, 60, 20);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "unexpected render error with dialog {:?} at 60x20",
            dialog
        );
    }
}

// ===========================================================================
// 23. Additional edge-case and combined-state tests
// ===========================================================================

#[test]
fn render_timeline_visible() {
    let mut app = app_with_messages();
    app.ui_state.timeline_visible = true;
    for &(w, h) in SIZES {
        let buf = assert_render_ok(&mut app, w, h);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "unexpected render error with timeline visible at {w}x{h}"
        );
    }
}

#[test]
fn render_empty_messages_with_sidebar_visible() {
    let mut app = test_app();
    app.ui_state.sidebar_visible = true;
    app.messages_state.messages.clear();
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with empty messages and sidebar"
    );
}

#[test]
fn render_tool_output_cases_do_not_error() {
    let cases = [
        (
            "tool-only `ls` output file1.rs/file2.rs at 80x24; expected no Rendering Error",
            "tc1",
            "ls",
            "file1.rs\nfile2.rs",
            100,
            0,
            1,
            80,
            24,
        ),
        (
            "ANSI-colored `cargo test` output at 100x32; expected no Rendering Error",
            "ansi_tc",
            "cargo test",
            "running tests\n\x1b[32m  passed\x1b[0m test_auth\n\x1b[31m  FAILED\x1b[0m test_crypto\n\x1b[1;33mwarning:\x1b[0m unused import",
            500,
            1,
            1,
            100,
            32,
        ),
    ];

    for (
        label,
        call_id,
        command,
        output,
        duration_ms,
        input_tokens,
        output_tokens,
        width,
        height,
    ) in cases
    {
        let mut app = test_app();
        app.messages_state.messages.add_tool_call(
            call_id.into(),
            "bash".into(),
            serde_json::json!({"command": command}),
        );
        app.messages_state.messages.update_tool_call(
            call_id,
            output.into(),
            ToolStatus::Completed,
            Some(duration_ms),
            Some(input_tokens),
            Some(output_tokens),
        );
        let buf = assert_render_ok(&mut app, width, height);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "case {label}: expected no Rendering Error for command {command:?} and output {output:?}"
        );
    }
}

#[test]
fn render_streaming_with_dialog_and_sidebar_and_toasts() {
    let mut app = app_streaming();
    app.ui_state.sidebar_visible = true;
    app.ui_state.dialog = Dialog::Help(HelpRoute::Command);
    app.messages_state.toasts.info("Streaming started");
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with streaming + dialog + sidebar + toasts"
    );
}

#[test]
fn render_pathological_content_with_sidebar_and_dialog() {
    let mut app = app_pathological_content();
    app.ui_state.sidebar_visible = true;
    app.ui_state.dialog = Dialog::Help(HelpRoute::Command);
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with pathological content + sidebar + dialog"
    );
}

#[test]
fn render_long_prompt_with_completions_and_sidebar() {
    let mut app = app_with_long_prompt();
    app.prompt_state.show_completions = true;
    app.ui_state.sidebar_visible = true;
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with long prompt + completions + sidebar"
    );
}

#[test]
fn render_multiple_dialogs_sequentially() {
    let dialogs = [
        Dialog::Help(HelpRoute::Command),
        Dialog::Model,
        Dialog::Tree,
        Dialog::Session,
        Dialog::AgentsInfo,
        Dialog::Mcp,
        Dialog::Keybind,
        Dialog::Theme,
    ];
    for dialog in &dialogs {
        let mut app = test_app();
        app.ui_state.dialog = dialog.clone();
        let buf = assert_render_ok(&mut app, 100, 32);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "unexpected render error with dialog {:?}",
            dialog
        );
        assert_render_ok(&mut app, 60, 20);
        assert_render_ok(&mut app, 40, 12);
    }
}

#[test]
fn render_tool_calls_with_sidebar_and_completions() {
    let mut app = app_with_tool_calls();
    app.ui_state.sidebar_visible = true;
    app.prompt_state.show_completions = true;
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with tool calls + sidebar + completions"
    );
}

#[test]
fn render_thinking_content_with_sidebar() {
    let mut app = test_app();
    app.ui_state.sidebar_visible = true;
    app.messages_state
        .messages
        .add_user_message("Explain this code".into(), None);
    app.messages_state
        .messages
        .add_reasoning("Let me analyze the code structure first...".into());
    app.messages_state
        .messages
        .add_assistant_text("Here is my analysis.".into());
    let buf = assert_render_ok(&mut app, 80, 24);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with thinking content and sidebar"
    );
}

#[test]
fn render_shell_cells_with_sidebar() {
    let mut app = test_app();
    app.ui_state.sidebar_visible = true;
    app.messages_state
        .messages
        .add_user_message("Run a command".into(), None);
    app.messages_state
        .messages
        .add_shell_cell(1, "ls -la", "/tmp");
    let buf = assert_render_ok(&mut app, 80, 24);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with shell cells and sidebar"
    );
}

#[test]
fn render_many_messages_with_all_overlays() {
    let mut app = test_app();
    for i in 0..50 {
        if i % 2 == 0 {
            app.messages_state
                .messages
                .add_user_message(format!("User message {i}"), None);
        } else {
            app.messages_state
                .messages
                .add_assistant_text(format!("Assistant response {i} with some content"));
        }
    }
    app.ui_state.sidebar_visible = true;
    app.ui_state.timeline_visible = true;
    app.prompt_state.show_completions = true;
    app.messages_state.toasts.info("Info toast");
    app.messages_state.toasts.warning("Warning toast");
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with many messages and all overlays"
    );
}

// ===========================================================================
// File / agent completions
// ===========================================================================

fn app_with_file_completions() -> App {
    let mut app = test_app();
    app.prompt_state.show_completions = true;
    app.prompt_state.completion_type = CompletionType::File;
    app.prompt_state.completion_filter = "src/".into();
    app.prompt_state.file_completions = vec![
        CompletionItem {
            label: "src/main.rs".into(),
            description: Some("Main entry point".into()),
            kind: CompletionItemKind::File,
        },
        CompletionItem {
            label: "src/lib.rs".into(),
            description: Some("Library root".into()),
            kind: CompletionItemKind::File,
        },
        CompletionItem {
            label: "src/utils/".into(),
            description: None,
            kind: CompletionItemKind::Directory,
        },
    ];
    app
}

#[test]
fn render_file_completions_all_sizes() {
    for &(w, h) in SIZES {
        let mut app = app_with_file_completions();
        let buf = assert_render_ok(&mut app, w, h);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "unexpected render error with file completions at {w}x{h}"
        );
    }
}

#[test]
fn render_file_completions_tiny_terminal() {
    let mut app = app_with_file_completions();
    let buf = assert_render_ok(&mut app, 40, 12);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with file completions on tiny terminal"
    );
}

fn app_with_agent_completions() -> App {
    let mut app = test_app();
    app.prompt_state.show_completions = true;
    app.prompt_state.completion_type = CompletionType::Agent;
    app.prompt_state.completion_filter = "@".into();
    app.prompt_state.agent_completions = vec![
        CompletionItem::new("research".into(), Some("Research agent".into())),
        CompletionItem::new("review".into(), Some("Code review agent".into())),
    ];
    app
}

#[test]
fn render_agent_completions_all_sizes() {
    for &(w, h) in SIZES {
        let mut app = app_with_agent_completions();
        let buf = assert_render_ok(&mut app, w, h);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "unexpected render error with agent completions at {w}x{h}"
        );
    }
}

#[test]
fn render_long_completion_labels() {
    let mut app = test_app();
    app.prompt_state.show_completions = true;
    app.prompt_state.completion_type = CompletionType::File;
    app.prompt_state.completion_filter = "".into();
    app.prompt_state.file_completions = vec![
        CompletionItem {
            label: "src/very/deeply/nested/module/path/to/a/long/file_name_that_exceeds_normal_width.rs".into(),
            description: Some("A deeply nested file with a very long path".into()),
            kind: CompletionItemKind::File,
        },
        CompletionItem {
            label: "another_extremely_long_filename_with_repeated_characters_to_test_overflow.rs".into(),
            description: Some("Long filename".into()),
            kind: CompletionItemKind::File,
        },
    ];
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with long completion labels"
    );
    // Also test at small size
    let buf = assert_render_ok(&mut app, 60, 20);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with long completion labels at small size"
    );
}

// ===========================================================================
// Search visible with matches / no matches
// ===========================================================================

fn app_with_search_and_matches() -> App {
    let mut app = test_app();
    app.ui_state
        .routes
        .navigate_to(Route::Session("test".to_string()));
    app.messages_state
        .messages
        .add_user_message("The quick brown fox jumps over the lazy dog".into(), None);
    app.messages_state
        .messages
        .add_assistant_text("Here is a fox in a box on a dock with a lock and a sock".to_string());
    app.messages_state.messages.search_visible = true;
    app.messages_state.messages.search_query = Some("fox".into());
    app.messages_state.messages.search_matches = vec![
        SearchMatch {
            msg_idx: 0,
            part_idx: 0,
            line_in_msg: 0,
            start: 16,
            end: 19,
        },
        SearchMatch {
            msg_idx: 1,
            part_idx: 0,
            line_in_msg: 0,
            start: 11,
            end: 14,
        },
    ];
    app.messages_state.messages.search_current = 0;
    app
}

#[test]
fn render_search_visible_with_matches_all_sizes() {
    for &(w, h) in SIZES {
        let mut app = app_with_search_and_matches();
        let buf = assert_render_ok(&mut app, w, h);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "unexpected render error with search and matches at {w}x{h}"
        );
    }
}

#[test]
fn render_search_visible_with_matches_contains_text() {
    let mut app = app_with_search_and_matches();
    let buf = assert_render_ok(&mut app, 100, 32);
    let text = text_in_buffer(&buf);
    assert!(
        text.contains("fox") || text.contains("SEARCH"),
        "expected search-related text in buffer"
    );
}

fn app_with_search_no_matches() -> App {
    let mut app = test_app();
    app.ui_state
        .routes
        .navigate_to(Route::Session("test".to_string()));
    app.messages_state
        .messages
        .add_user_message("Hello world".into(), None);
    app.messages_state.messages.search_visible = true;
    app.messages_state.messages.search_query = Some("zzz_nonexistent".into());
    app.messages_state.messages.search_matches = vec![];
    app.messages_state.messages.search_current = 0;
    app
}

#[test]
fn render_search_visible_no_matches_all_sizes() {
    for &(w, h) in SIZES {
        let mut app = app_with_search_no_matches();
        let buf = assert_render_ok(&mut app, w, h);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "unexpected render error with search and no matches at {w}x{h}"
        );
    }
}

#[test]
fn render_search_visible_no_matches_shows_no_matches() {
    let mut app = app_with_search_no_matches();
    let buf = assert_render_ok(&mut app, 100, 32);
    let text = text_in_buffer(&buf);
    assert!(
        text.contains("no matches") || text.contains("SEARCH"),
        "expected 'no matches' or search indicator in buffer"
    );
}

// ===========================================================================
// Multi-line diagnostics toast
// ===========================================================================

#[test]
fn render_multiline_diagnostics_toast() {
    let mut app = test_app();
    app.messages_state.toasts.error(
        "Diagnostics:\n  warning: unused variable `x`\n  error[E0308]: mismatched types\n    --> src/main.rs:10:5\n     |\n10   |     let x: i32 = \"hello\";",
    );
    app.messages_state.toasts.info("Build finished with errors");
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with multi-line diagnostics toast"
    );
    let text = text_in_buffer(&buf);
    assert!(
        text.contains("Diagnostics") || text.contains("Build"),
        "expected diagnostics or build text in buffer"
    );
}

#[test]
fn render_multiline_diagnostics_toast_tiny() {
    let mut app = test_app();
    app.messages_state
        .toasts
        .error("Diagnostics:\n  warning: unused variable `x`\n  error[E0308]: mismatched types");
    let buf = assert_render_ok(&mut app, 40, 12);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with multi-line diagnostics toast on tiny terminal"
    );
}

// ===========================================================================
// Phase 9 gap-fill: sidebar goal/todo, combining marks, ANSI in tool output,
//                   memory/doctor toast content
// ===========================================================================

/// Create a test app with sidebar goal, plan, and todos populated.
fn app_with_sidebar_goals_todos() -> App {
    let mut app = test_app();
    app.ui_state.sidebar_visible = true;

    // Goal
    app.sidebar
        .set_goal(Some("Implement the new auth module".into()));

    // Plan with mixed statuses
    app.sidebar.set_plan(Some(AgentPlan {
        items: vec![
            AgentPlanItem {
                id: "p1".into(),
                text: "Design API surface".into(),
                status: PlanItemStatus::Done,
                note: None,
            },
            AgentPlanItem {
                id: "p2".into(),
                text: "Implement token storage".into(),
                status: PlanItemStatus::InProgress,
                note: Some("Working on AES encryption".into()),
            },
            AgentPlanItem {
                id: "p3".into(),
                text: "Write integration tests".into(),
                status: PlanItemStatus::Pending,
                note: None,
            },
            AgentPlanItem {
                id: "p4".into(),
                text: "Deprecated migration path".into(),
                status: PlanItemStatus::Skipped,
                note: Some("No longer needed".into()),
            },
            AgentPlanItem {
                id: "p5".into(),
                text: "Blocked on upstream issue".into(),
                status: PlanItemStatus::Blocked,
                note: Some("Waiting for #1234".into()),
            },
        ],
        updated_at: chrono::Utc::now(),
    }));

    // Todos with mixed statuses
    app.set_todos(vec![
        TodoEntry {
            content: "Review error handling".into(),
            status: "completed".into(),
            priority: "high".into(),
        },
        TodoEntry {
            content: "Add unit tests for crypto module".into(),
            status: "in_progress".into(),
            priority: "high".into(),
        },
        TodoEntry {
            content: "Update documentation".into(),
            status: "pending".into(),
            priority: "medium".into(),
        },
    ]);

    app
}

#[test]
fn render_sidebar_goal_todo_plan_snippets() {
    for &(w, h) in SIZES {
        let mut app = app_with_sidebar_goals_todos();
        let buf = assert_render_ok(&mut app, w, h);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "unexpected render error with sidebar goal/plan/todos at {w}x{h}"
        );
    }
}

#[test]
fn render_sidebar_goal_todo_plan_contains_text() {
    let mut app = app_with_sidebar_goals_todos();
    // Use a tall terminal so all sidebar sections are visible
    let buf = assert_render_ok(&mut app, 160, 60);
    let text = text_in_buffer(&buf);
    // At a wide+tall size, goal and/or todo text should appear in the sidebar
    assert!(
        text.contains("auth")
            || text.contains("Implement")
            || text.contains("Review")
            || text.contains("Todo")
            || text.contains("Goal")
            || text.contains("Plan"),
        "expected goal, plan, or todo text in sidebar"
    );
}

#[test]
fn render_real_combining_marks() {
    let mut app = test_app();
    // Real Unicode combining mark sequences (not precomposed characters)
    app.messages_state.messages.add_user_message(
        "cafe\u{0301} naive\u{0308} resume\u{0301} Zos\u{0301}".into(),
        None,
    );
    // Also test combining marks in assistant text
    app.messages_state
        .messages
        .add_assistant_text("e\u{0301} i\u{0308} u\u{0308} overline\u{0305}".into());
    let buf = assert_render_ok(&mut app, 80, 24);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with real Unicode combining marks"
    );
}

#[test]
fn render_memory_and_doctor_toasts() {
    let mut app = test_app();
    // Simulate memory summary result as toast (matches apply_memory_result path)
    app.messages_state.toasts.info(
        "Memory summary:\n  - rust error handling patterns\n  - tokio async patterns\n  - TUI component architecture",
    );
    // Simulate doctor result as toast (matches apply_doctor_result path)
    app.messages_state
        .toasts
        .info("Doctor: LSP servers healthy\n  rust-analyzer: running\n  0 errors detected");
    // Also test error variant
    app.messages_state
        .toasts
        .error("Memory store unreachable: connection refused");
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        !buffer_contains(&buf, "Rendering Error"),
        "unexpected render error with memory/doctor toasts"
    );
    let text = text_in_buffer(&buf);
    assert!(
        text.contains("Memory") || text.contains("Doctor"),
        "expected memory or doctor text in buffer"
    );
}

// ---------------------------------------------------------------------------
// Regression: Bug 1 — info dialog content updates on reopen while mounted.
// ---------------------------------------------------------------------------

#[test]
fn info_dialog_reopen_updates_focus_stack_content() {
    use codegg_tui::components::component::DialogType;
    use codegg_tui::components::dialogs::info::{InfoDialog, InfoType};
    use std::sync::Arc;

    let mut app = test_app();

    // Drive the same live update logic `open_info_dialog` performs.
    fn mount_info(app: &mut codegg_tui::app::App, lines: Vec<String>) {
        let theme = Arc::clone(&app.ui_state.theme);
        if let Some(dialog) = app.focus_manager.dialog_mut_any::<InfoDialog>() {
            dialog.set_info_type(InfoType::DoctorReport);
            dialog.set_content(lines);
            dialog.set_theme(&theme);
        } else {
            let dialog = InfoDialog::new(theme, InfoType::DoctorReport, lines);
            app.focus_manager.push(Box::new(dialog));
        }
    }

    mount_info(&mut app, vec!["alpha".to_string(), "1234".to_string()]);
    {
        let content = app
            .focus_manager
            .with_component::<InfoDialog, _>(|dialog| dialog.content_lines().to_vec())
            .expect("focus stack should have an InfoDialog");
        assert!(content.contains(&"1234".to_string()));
    }

    // Re-mount with new content while the previous InfoDialog is still
    // on the focus stack. Pre-fix, the focus stack held the stale
    // clone and continued to render the old report.
    mount_info(&mut app, vec!["beta".to_string(), "9876".to_string()]);

    let cached = app
        .focus_manager
        .with_component::<InfoDialog, _>(|dialog| dialog.content_lines().to_vec())
        .expect("focus stack should still have an InfoDialog");
    assert!(
        cached.contains(&"9876".to_string()),
        "live InfoDialog should have new content, got {:?}",
        cached
    );
    assert!(
        !cached.contains(&"1234".to_string()),
        "live InfoDialog should no longer show old content, got {:?}",
        cached
    );

    let rendered = app
        .focus_manager
        .with_component::<InfoDialog, _>(|dialog| dialog.content_lines().to_vec())
        .expect("focus stack should still have an InfoDialog");
    assert!(
        rendered.contains(&"9876".to_string()),
        "focus-stack component should reflect the new content, got {:?}",
        rendered
    );
    assert!(
        !rendered.contains(&"1234".to_string()),
        "focus-stack component should no longer show the old content, got {:?}",
        rendered
    );
    assert_eq!(
        app.focus_manager.active_dialog_type(),
        DialogType::DoctorReport,
        "focus stack should still report DoctorReport"
    );
}

/// Regression: the palette sized its list at `max_h + 1` while drawing a
/// `Borders::ALL` block, so a single exact match rendered zero rows.
///
/// Reads only the text *above* the prompt row band, so a popup assertion cannot
/// be satisfied by the prompt's own echoed input.
fn text_above_prompt(buffer: &Buffer, prompt_top: u16) -> String {
    let mut text = String::new();
    for y in 0..prompt_top.min(buffer.area.height) {
        for x in 0..buffer.area.width {
            let cell = &buffer[(x, y)];
            text.push(cell.symbol().chars().next().unwrap_or(' '));
        }
        text.push('\n');
    }
    text
}

#[test]
fn command_palette_shows_single_exact_match() {
    let mut app = test_app();
    // The hierarchical completion path is /plugin doctor; its exact child
    // query narrows the live popup without mutating retired palette state.
    for c in "/plugin doctor".chars() {
        app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    assert!(app.prompt_state.show_completions);
    let expected = "doctor";

    let buf = assert_render_ok(&mut app, 100, 32);
    // The premise is a popup holding **exactly one** row: the off-by-one this
    // test was written for rendered zero rows at that height.
    assert_eq!(
        app.completion_visible_rows, 1,
        "fixture must produce exactly one match to exercise the off-by-one"
    );
    // Assert above the prompt band only: the prompt echoes the typed query, so
    // a whole-buffer search would pass even when the popup renders nothing.
    let prompt_top = app.frame_plan.prompt.y;
    let above = text_above_prompt(&buf, prompt_top);
    assert!(
        above.to_lowercase().contains(expected),
        "the exact child {expected:?} must be rendered in the popup; rows above the prompt were {:?}",
        above
    );
    assert!(
        !above.to_lowercase().contains("disable"),
        "the exact query must not leave sibling matches in the popup: {:?}",
        above
    );
}

/// The completion popup is the single slash-command surface now: it is driven
/// by real typing, not by poking `CommandPalette` state directly. Poking that
/// state no longer renders anything, because `CommandPalette` was retired as
/// the popup renderer.
#[test]
fn command_palette_renders_navigation_hint() {
    let mut app = test_app();
    for ch in "/connect".chars() {
        app.on_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }
    assert!(
        app.prompt_state.show_completions,
        "typing a slash query must open the completion popup"
    );
    let buf = assert_render_ok(&mut app, 100, 32);
    assert!(
        buffer_contains(&buf, "navigate"),
        "the popup hint must render; got {:?}",
        text_in_buffer(&buf)
    );
}

/// The palette grows upward from the prompt, so it must never claim rows it
/// does not have, and it must stay inside the prompt column.
#[test]
fn command_palette_respects_small_terminals() {
    for &(w, h) in &[(60u16, 12u16), (40, 8), (30, 6)] {
        let mut app = test_app();
        app.ui_state.command_mode = true;
        app.dialog_state.command_palette.set_query("/");
        let buf = assert_render_ok(&mut app, w, h);
        assert!(
            !buffer_contains(&buf, "Rendering Error"),
            "command palette must not error at {w}x{h}"
        );
    }
}

/// Regression: with inline completions open, `handle_completion_key` pushed
/// typed characters into `completion_filter` and returned `true`, which made
/// `on_key` return before `TuiMsg::CharInput` could reach `on_char`. The
/// character never entered the prompt widget, so the prompt froze after the
/// trigger character and the filter drifted away from the visible text.
#[test]
fn prompt_still_accepts_characters_while_completions_are_open() {
    let mut app = test_app();
    // `@` opens agent/file completions without entering command mode, which is
    // the state that used to swallow every subsequent keystroke.
    for c in "@re".chars() {
        app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    assert!(
        app.prompt_state.show_completions,
        "fixture must have completions open"
    );
    assert_eq!(
        app.prompt_state.prompt.get_text(),
        "@re",
        "typed characters must reach the prompt while completions are open"
    );
    assert_eq!(
        app.prompt_state.completion_filter, "@re",
        "the derived filter must track the prompt text, not drift from it"
    );
}

/// The mirror case: Backspace used to pop only the filter, desynchronising it
/// from the prompt text and leaving both permanently out of step.
#[test]
fn backspace_updates_prompt_and_filter_together_while_completions_open() {
    let mut app = test_app();
    for c in "@re".chars() {
        app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    app.on_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
    assert_eq!(
        app.prompt_state.prompt.get_text(),
        "@r",
        "backspace must edit the prompt"
    );
    assert_eq!(
        app.prompt_state.completion_filter, "@r",
        "the derived filter must follow the prompt after backspace"
    );
}

/// The popup, keyboard navigation, mouse hit-testing, and Tab-accept each
/// used to derive their own ordering. The popup rendered fuzzy-ranked
/// matches, `accept_completion` resolved through a prefix filter in catalog
/// order, and the hit-test rect was sized from the unfiltered list — so
/// selecting a highlighted entry could insert a different command.
///
/// This asserts the invariant directly: whatever the popup draws first is
/// what accepting that row inserts.
#[test]
fn completion_popup_order_matches_tab_accept_order() {
    let mut app = test_app();
    app.prompt_state.completion_type = CompletionType::Slash;
    app.prompt_state.show_completions = true;
    app.ui_state.command_mode = true;
    app.prompt_state.prompt.set_text("/agents ".into());
    app.prompt_state
        .prompt
        .set_cursor_at_column(0, "/agents ".len());

    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).expect("terminal");
    terminal
        .draw(|frame| app.render(frame))
        .expect("render completions");

    let area = app
        .frame_plan
        .completion
        .expect("completion overlay should publish its rect");
    // Row 0 is the popup border, so the first entry is at `area.y + 1`.
    let drawn_first = {
        let buf = terminal.backend().buffer();
        (area.x..area.x + area.width)
            .map(|x| buf[(x, area.y + 1)].symbol().to_string())
            .collect::<String>()
    };
    let expected = ["--all", "diff", "reload", "show", "validate"]
        .into_iter()
        .find(|label| drawn_first.contains(label))
        .unwrap_or_else(|| panic!("no completion row drawn: {drawn_first:?}"));

    // Tab completes the selected row without dispatching it.
    app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));

    assert_eq!(
        app.prompt_state.prompt.get_text(),
        format!("/agents {expected}"),
        "Tab must insert the first row the popup drew"
    );
    assert!(app.ui_state.command_mode, "Tab must not execute a command");
}

/// A filtered completion list must not size its click target from the
/// unfiltered catalog: clicks landing below the drawn rows previously
/// selected entries that were never rendered.
#[test]
fn completion_hit_rect_covers_only_drawn_rows() {
    let mut app = test_app();
    app.prompt_state.completion_type = CompletionType::Slash;
    app.prompt_state.show_completions = true;
    app.prompt_state.prompt.set_text("/".into());
    app.prompt_state.prompt.set_cursor_at_column(0, 1);

    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).expect("terminal");
    terminal
        .draw(|frame| app.render(frame))
        .expect("render with filtered completions");

    let area = app
        .frame_plan
        .completion
        .expect("completion overlay should publish its rect");
    assert_eq!(
        area.height as usize - 2,
        app.completion_visible_rows,
        "hit rect must match the rows actually drawn"
    );
    assert!(
        app.completion_visible_rows <= 8,
        "popup is capped at 8 rows, got {}",
        app.completion_visible_rows
    );
}

#[test]
fn slash_completion_levels_render_breadcrumbs_and_argument_hints() {
    for (query, breadcrumb) in [
        ("/", "/"),
        ("/agents ", "/agents"),
        ("/collaborators ", "/collaborators"),
    ] {
        let mut app = test_app();
        app.prompt_state.completion_type = CompletionType::Slash;
        app.prompt_state.show_completions = true;
        app.prompt_state.prompt.set_text(query.into());
        app.prompt_state.prompt.set_cursor_at_column(0, query.len());
        let buffer = assert_render_ok(&mut app, 120, 32);
        let rendered = text_in_buffer(&buffer);
        assert!(
            rendered.contains(breadcrumb),
            "the popup border should show {breadcrumb:?}: {rendered:?}"
        );
        match query {
            "/" => assert!(
                !rendered.contains("--all"),
                "the root level must not leak a child form: {rendered:?}"
            ),
            "/agents " => {
                for form in ["--all", "diff", "reload", "show", "validate"] {
                    assert!(rendered.contains(form), "missing {form:?}: {rendered:?}");
                }
            }
            "/collaborators " => assert!(
                rendered.contains("presence"),
                "the collaborator child should be visible: {rendered:?}"
            ),
            _ => unreachable!(),
        }
    }

    let mut app = test_app();
    let query = "/agents show ";
    app.prompt_state.completion_type = CompletionType::Slash;
    app.prompt_state.show_completions = true;
    app.prompt_state.prompt.set_text(query.into());
    app.prompt_state.prompt.set_cursor_at_column(0, query.len());
    let buffer = assert_render_ok(&mut app, 120, 32);
    let rendered = text_in_buffer(&buffer);
    assert!(
        rendered.contains("accepted args: <name>"),
        "a required leaf argument should be shown instead of No results: {rendered:?}"
    );
}

// ---------------------------------------------------------------------------
// Outer frame corners
// ---------------------------------------------------------------------------

/// The bottom-left cell of the frame must be a corner, not the vertical bar
/// of the left strip.
///
/// Regression: the lower corners were anchored on the footer's last row, one
/// row *above* the bottom edge, so the status line wore a stray `└` and the
/// frame never closed.
#[test]
fn the_bottom_left_cell_is_a_corner_and_not_a_bare_vertical_bar() {
    let mut app = test_app();
    let (width, height) = (100u16, 24u16);
    let buf = render_app_to_buffer(&mut app, width, height);

    let bottom_row = height - 1;
    assert_eq!(
        buf[(0, bottom_row)].symbol(),
        "└",
        "the bottom-left cell must close the frame"
    );

    // The left border's own column above it is a plain vertical bar, which
    // is what makes the corner distinguishable rather than a stray glyph.
    assert_eq!(
        buf[(0, bottom_row - 1)].symbol(),
        "│",
        "the left border continues above the corner"
    );
}

#[test]
fn no_corner_is_stranded_above_the_bottom_edge() {
    // The other half: a `└` on the status row would look like a second, unconnected corner.
    let mut app = test_app();
    let (width, height) = (100u16, 24u16);
    let buf = render_app_to_buffer(&mut app, width, height);

    for y in 0..height - 1 {
        let symbol = buf[(0, y)].symbol();
        assert_ne!(
            symbol, "└",
            "a bottom-left corner is stranded at row {y}, above the real bottom edge"
        );
    }
}

fn set_observer_render_status(app: &mut App, session_id: &str, status: &str) {
    let request_id = app
        .observer
        .begin_observe("project-observer", session_id)
        .expect("valid observer target");
    let epoch = app.observer.reconnect_epoch;
    match status {
        "connecting" => {}
        "live" => assert!(app.observer.apply_subscribed(
            request_id,
            "project-observer",
            session_id,
            codegg::protocol::projection::ProjectionSubscriptionId::new("observer-subscription"),
            codegg::protocol::projection::ProjectionCursor {
                stream_id: codegg::protocol::projection::ProjectionStreamId::new("observer-stream")
                    .expect("valid observer stream"),
                event_seq: 0,
                projection_version: 1,
            },
            epoch,
        )),
        "unavailable" => assert!(app.observer.apply_denied(request_id, session_id, epoch)),
        "stale" => assert!(app.observer.apply_error(
            request_id,
            session_id,
            "private-secret-must-not-render".to_string(),
            false,
            epoch,
        )),
        _ => panic!("unknown test observer status: {status}"),
    }
}

#[test]
fn observer_lifecycle_status_is_visible_on_each_route() {
    let routes = [
        Route::Home,
        Route::Session("route-session".to_string()),
        Route::Workspace,
        Route::Editor,
    ];
    let statuses = [
        ("connecting", "connecting"),
        ("live", "live"),
        ("unavailable", "unavailable"),
        ("stale", "stale"),
    ];

    for (status, visible_status) in statuses {
        for route in routes.iter().cloned() {
            let mut app = test_app();
            if matches!(&route, Route::Workspace) {
                let return_tab = app.project_tabs.active_tab_id().cloned();
                let epoch = app.routing_registry.reconnect_epoch;
                app.dialog_state.workspace_dashboard =
                    Some(WorkspaceDashboardState::new(return_tab, epoch));
            }
            set_observer_render_status(&mut app, "session-observer-target", status);
            app.ui_state.routes.navigate_to(route.clone());

            let buffer = render_app_to_buffer(&mut app, 100, 30);
            let rows = (0..buffer.area.height)
                .map(|y| text_row(&buffer, y))
                .collect::<Vec<_>>();
            let header = rows
                .iter()
                .find(|row| row.contains("OBS"))
                .unwrap_or_else(|| panic!("missing observer title row on {route:?}: {rows:?}"));
            assert!(header.contains("read-only"), "missing guard: {header:?}");
            assert!(
                header.contains(visible_status),
                "missing {status} state on {route:?}: {header:?}"
            );
            assert!(
                !["codegg", "PROJECTS", "editor"]
                    .iter()
                    .any(|route_title| header.contains(route_title)),
                "observer header must not expose the underlying route context: {header:?}"
            );
            assert!(
                !text_in_buffer(&buffer).contains("private-secret-must-not-render"),
                "observer errors must not leak through the header"
            );
        }
    }
}

#[test]
fn observer_status_fits_a_narrow_header_without_truncating_the_guard_or_state() {
    let mut app = test_app();
    set_observer_render_status(
        &mut app,
        "session-observer-target-that-is-deliberately-long",
        "stale",
    );

    let buffer = render_app_to_buffer(&mut app, 40, 12);
    let rows = (0..buffer.area.height)
        .map(|y| text_row(&buffer, y))
        .collect::<Vec<_>>();
    let header = rows
        .iter()
        .find(|row| row.contains("read-only"))
        .unwrap_or_else(|| panic!("read-only observer title row missing: {rows:?}"));
    assert!(
        header.contains("read-only"),
        "guard was clipped: {header:?}"
    );
    assert!(header.contains("stale"), "state was clipped: {header:?}");
    assert!(header.contains("session-"), "locator missing: {header:?}");
    assert!(header.contains("…"), "locator was not elided: {header:?}");
    assert!(!text_in_buffer(&buffer).contains("private-secret-must-not-render"));
}

#[test]
fn observer_one_row_header_preserves_its_right_corner() {
    let mut app = test_app();
    set_observer_render_status(&mut app, "session-observer-target", "stale");
    app.ui_state
        .routes
        .navigate_to(Route::Session("route-session".to_string()));
    let buffer = render_app_to_buffer(&mut app, 40, 12);
    let header = app.frame_plan.header;
    assert_eq!(header.height, 1, "the ordinary header is a single row");
    let right_x = app.frame_plan.pane.x + app.frame_plan.pane.width - 1;
    let corner_y = header.y + header.height - 1;
    assert_eq!(
        buffer[(right_x, corner_y)].symbol(),
        "┐",
        "the observer title must not overwrite the one-row header corner"
    );
    assert!(text_row(&buffer, corner_y).contains("OBS"));
}

#[test]
fn observer_status_survives_workspace_without_dashboard_and_early_returns() {
    let mut app = test_app();
    set_observer_render_status(&mut app, "session-observer-target", "stale");
    app.ui_state.routes.navigate_to(Route::Workspace);
    let buffer = render_app_to_buffer(&mut app, 100, 12);
    let title = text_row(&buffer, 0);
    assert!(
        title.contains("read-only"),
        "observer guard missing: {title:?}"
    );
    assert!(title.contains("stale"), "observer state missing: {title:?}");
    let workspace_body = text_in_buffer(&buffer);
    assert!(
        workspace_body.contains("Waiting for a fresh authorized projection"),
        "observer activity should replace Workspace content: {workspace_body:?}"
    );
    assert!(
        !workspace_body.contains("Project view closed"),
        "the Workspace fallback must not render through the observer viewport"
    );

    for (width, height) in [(100, 6), (39, 12), (8, 4)] {
        let mut app = test_app();
        let return_tab = app.project_tabs.active_tab_id().cloned();
        let epoch = app.routing_registry.reconnect_epoch;
        app.dialog_state.workspace_dashboard =
            Some(WorkspaceDashboardState::new(return_tab, epoch));
        set_observer_render_status(&mut app, "session-observer-target", "stale");
        app.ui_state.routes.navigate_to(Route::Workspace);
        let buffer = render_app_to_buffer(&mut app, width, height);
        let title = text_row(&buffer, 0);
        assert!(
            title.contains("stale"),
            "observer status missing from {width}x{height} Workspace early return: {title:?}"
        );
        if width == 8 {
            assert!(
                title.contains("RO stale"),
                "tiny status should compact: {title:?}"
            );
        }
        assert!(!text_in_buffer(&buffer).contains("private-secret-must-not-render"));
    }
}
