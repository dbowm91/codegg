//! App-level visibility authority for the contextual space menu.
//!
//! The menu is transient UI state: one open flag, the surface it belongs to,
//! the nested editor path and any provider submenu path, plus the route/tab
//! context it was opened in so a stale menu closes on a navigation. No durable
//! state is introduced. See `architecture/tui.md`.

use crate::app::state::center_tabs::CenterTabRef;
use crate::editor_keymap::MenuPath;
use crate::panels::SidePanelId;
use crate::route::Route;

/// Which surface's entries the open menu is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceMenuSource {
    /// The open document buffer on the editor route.
    Editor,
    /// The composer / main LLM buffer.
    Composer,
    /// The editor route's file-tree pane.
    FilesTree,
    /// A docked side panel.
    SidePanel(SidePanelId),
}

impl Default for SpaceMenuSource {
    fn default() -> Self {
        Self::Composer
    }
}

/// The navigation context a menu was opened under.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SpaceMenuContext {
    /// The active route.
    pub route: Route,
    /// Daemon session id of the active tab, when bound.
    pub session_id: Option<String>,
    /// Active center tab.
    pub center_tab: Option<CenterTabRef>,
    /// Document path on the editor route, when open.
    pub document_path: Option<String>,
}

/// The single visible-menu authority.
#[derive(Debug, Clone, PartialEq)]
pub struct SpaceMenuState {
    /// Whether the box is painted.
    pub open: bool,
    /// The surface whose provider supplies entries.
    pub source: SpaceMenuSource,
    /// Nested path for the editor's configured menu.
    pub path: MenuPath,
    /// Submenu path for non-editor providers (e.g. the files panel's path and git submenus).
    pub submenu_path: Vec<String>,
    /// Navigation context the menu was opened in.
    pub context: SpaceMenuContext,
}

impl Default for SpaceMenuState {
    fn default() -> Self {
        Self {
            open: false,
            source: SpaceMenuSource::default(),
            path: MenuPath::root(),
            submenu_path: Vec::new(),
            context: SpaceMenuContext::default(),
        }
    }
}

impl SpaceMenuState {
    /// Whether the menu is currently painted.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Open (or keep open) the menu on `source` with the given editor path
    /// and navigation context.
    pub fn open_on(&mut self, source: SpaceMenuSource, path: MenuPath, context: SpaceMenuContext) {
        self.open = true;
        self.source = source;
        self.path = path;
        self.submenu_path.clear();
        self.context = context;
    }

    /// Close the menu, resetting transient paths.
    pub fn close(&mut self) {
        self.open = false;
        self.path = MenuPath::root();
        self.submenu_path.clear();
    }

    /// Whether `context` differs from the context the menu was opened in.
    pub fn context_changed(&self, context: &SpaceMenuContext) -> bool {
        self.context != *context
    }

    /// The title path for a non-editor provider submenu.
    pub fn submenu_title(&self) -> String {
        if self.submenu_path.is_empty() {
            "space".to_string()
        } else {
            format!("space {}", self.submenu_path.join(" "))
        }
    }
}
