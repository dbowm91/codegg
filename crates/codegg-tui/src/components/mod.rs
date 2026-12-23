//! # TUI Components
//!
//! ## Architecture
//!
//! The component map — what is always visible, what is an overlay, what is a
//! dialog, and what renders tool output — is in `architecture/tui.md`.
//!
//! ## Widget Implementation Pattern
//!
//! Widgets follow a consistent pattern:
//!
//! ```rust,ignore
//! pub struct MyWidget {
//!     state: WidgetState,
//!     theme: Theme,
//! }
//!
//! impl MyWidget {
//!     pub fn new() -> Self { ... }
//!     pub fn set_theme(&mut self, theme: Theme) { self.theme = theme; }
//! }
//!
//! impl Widget for MyWidget {
//!     fn render(self, area: Rect, buf: &mut Buffer) { ... }
//! }
//! ```
//!
//! Key conventions:
//! - `set_theme()` updates theme before rendering
//! - Widget holds its own state (no separate state object)
//! - Selection/cursor state managed internally
//! - Theme passed via `set_theme()` or constructor

pub mod change_review;
pub mod completion_overlay;
pub mod component;
pub mod dialog_size;
pub mod dialogs;
pub mod diff;
pub mod editor;
pub mod file_tree;
pub mod hint_line;
pub mod image;
pub mod list_filter;
pub mod list_paint;
pub mod media_placeholder;
pub mod messages;
pub mod notification;
pub mod plugin_renderer;
pub mod prompt;
pub mod scroll;
pub mod section;
pub mod session_sections;
pub mod session_vitals;
pub mod sidebar;
pub mod space_menu;
pub mod spinner;
pub mod status_bar;
pub mod status_segments;
pub mod toast;
pub mod tool_output;
pub mod ui_node_renderer;
