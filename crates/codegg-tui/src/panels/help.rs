//! Keybinding reference as a swappable side panel.
//!
//! ## Relationship to `/help`
//!
//! Not a peer implementation — a *host* for the very same [`HelpDialog`].
//! The panel holds a dialog and paints it with
//! [`HelpDialog::render_into`], so the filter, the NOR/INS badge, the
//! scrollbar, the row format, and the footer all come from one place. That
//! is the difference between "docking the box moves it" and "docking the box
//! gives you a similar panel": with a shared widget there is nothing to keep
//! in sync, so `/help` and the panel cannot drift apart the way the previous
//! chat pair did.
//!
//! The only thing the panel adds is its **edge** — the border, the name and
//! the focus marker — because "is this region focused" is a host fact the
//! dialog cannot know about itself. That edge comes from `PanelChrome`, so it
//! matches every other panel's.

use crossterm::event::KeyEvent;
use ratatui::{buffer::Buffer, layout::Rect};

use crate::components::component::Component;
use crate::components::dialogs::help::HelpDialog;
use crate::components::hint_line::HintLine;
use crate::input::{InputAction, InputMode};
use crate::theme::Theme;

use super::chrome::PanelChrome;
use super::{PanelCtx, PanelHints, PanelKey, SidePanel, SidePanelId};

/// The docked form of `/help`.
#[derive(Debug)]
pub struct HelpPanel {
    dialog: HelpDialog,
    /// The vim setting the current rows were built for.
    ///
    /// Re-derived on every activate and render so a config reload changes
    /// what the panel lists, instead of leaving it describing a mode that is
    /// no longer on. A mismatch rebuilds the row set; the query is dropped
    /// with it, which is the honest trade — a stale filter over a rebuilt
    /// list would silently describe a different set than the rows shown.
    vim_mode: bool,
}

impl Default for HelpPanel {
    fn default() -> Self {
        Self {
            // Built here, in Normal, rather than left to the first paint. The
            // rows exist from construction so the default mode is a fact
            // about the panel instead of a side effect of having been drawn
            // once — and it is the fact a user meets first: they scroll.
            dialog: HelpDialog::new_with_mode(
                std::sync::Arc::new(Theme::default()),
                false,
                InputMode::Normal,
            ),
            vim_mode: false,
        }
    }
}

impl HelpPanel {
    /// The filter and mode, exposed for the parity tests that cannot read
    /// what the render drew.
    pub fn dialog(&self) -> &HelpDialog {
        &self.dialog
    }
}

impl SidePanel for HelpPanel {
    fn id(&self) -> SidePanelId {
        SidePanelId::Help
    }

    fn render(&mut self, ctx: &mut PanelCtx<'_>, buf: &mut Buffer, area: Rect) {
        // Built on first paint and rebuilt only when vim mode changes, so
        // the common path does no allocation at all.
        if ctx.vim_mode != self.vim_mode || self.dialog.rows_len() == 0 {
            self.vim_mode = ctx.vim_mode;
            let dialog = HelpDialog::new_with_mode(
                std::sync::Arc::clone(&ctx.theme),
                self.vim_mode,
                InputMode::Normal,
            );
            self.dialog = match ctx.keymap {
                Some(keymap) => dialog.with_keymap(keymap),
                None => dialog,
            };
        }
        // The panel's edge is the shared chrome's: the border, the name and
        // the focus marker all sit on the panel, and the dialog paints its
        // four sections inside the area left for them.
        let inner =
            PanelChrome::new(SidePanelId::Help.label(), ctx.focused, &ctx.theme).draw(area, buf);
        self.dialog.render_into(buf, inner, &ctx.theme);
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        _action: Option<InputAction>,
        _ctx: &mut PanelCtx<'_>,
    ) -> PanelKey {
        // The widget owns its keymap, including the directional that docks
        // it — which is why the widget tracks mode at all. Everything it does
        // not claim is still consumed: a stray `j` must never fall through to
        // the composer and start an agent turn.
        match self.dialog.handle_key(key) {
            Some(msg) => PanelKey::Intent(msg),
            None => PanelKey::Consumed,
        }
    }

    /// The help filter is a text field; looking at the list is not.
    fn claims_space_text(&self, _ctx: &PanelCtx<'_>) -> bool {
        self.dialog.claims_space_text()
    }

    fn composer_hints(&self, hints: &PanelHints<'_>) -> Option<String> {
        if !hints.focused {
            return None;
        }
        // Mode-aware because the two modes genuinely have different verbs:
        // naming "type to filter" to a user who is in Normal is how they end
        // up pressing `j` and concluding the panel is broken.
        let normal = self.dialog.input_mode() == InputMode::Normal;
        let mut hint = HintLine::new();
        hint.push("HELP", "")
            .push(if normal { "NOR" } else { "INS" }, "");
        if normal {
            hint.push("j/k", "scroll").push("i", "filter");
        } else {
            hint.push("type", "to filter").push("Esc", "normal");
        }
        hint.push("Shift+←", "back");
        Some(hint.render(0))
    }
}
