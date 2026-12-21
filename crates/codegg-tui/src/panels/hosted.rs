//! Generic side panel for any box that can dock into the column.
//!
//! ## Why this exists
//!
//! So this module adds one adapter instead. [`HostPanel`] holds a
//! `Box<dyn Component>` — the *same* component the modal stack mounted — and
//! paints it into the side column. Docking therefore does not "make a similar
//! panel", it **moves the box**: [`SidePanelHost::adopt`](super::SidePanelHost::adopt)
//! is handed the component that [`FocusManager::pop`] returned, so the panel
//! shows the identical filter, cursor, scroll offset and selection the box was
//! showing a frame earlier.
//!
//! ## The render bridge
//!
//! This is a *bridge*, not the destination. It costs one small allocation per
//! panel per frame, and it is the only reason a dockable box can be adopted
//! without touching that box. A widget that wants to render into a buffer
//! directly should grow its own `render_into` — as `HelpDialog` did — and the
//! host should prefer it; see [`HostPanel::render`], which checks for exactly
//! that before falling back.
//!
//! ## Why the content is not fetched here
//!
//! A panel renders from already-resolved frontend state; it never opens a
//! client or resolves a project. That is why an adopted panel is empty until a
//! box is docked into it: the box was the thing that fetched the content. A
//! panel selected straight from the manager with nothing adopted renders an
//! explicit placeholder describing the panel's **state**, because an empty
//! bordered box is indistinguishable from a rendering bug.

use std::sync::Arc;

use crossterm::event::KeyEvent;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};
use ratatui::{buffer::Buffer, Frame};

use crate::app::TuiMsg;
use crate::components::component::{Component, DialogType};
use crate::components::hint_line::HintLine;
use crate::theme::Theme;

use super::{PanelCtx, PanelHints, PanelKey, SidePanel, SidePanelId};

/// A side panel that hosts one existing modal component.
///
/// Constructed either by adopting the component a box was running
/// ([`adopt`](super::SidePanelHost::adopt)) — the docked case, which has live
/// content — or with a [`Placeholder`] (the manager case, which does not).
pub struct HostPanel {
    id: SidePanelId,
    widget: Box<dyn Component>,
}

impl HostPanel {
    /// Host `widget` as the panel for `id`.
    pub fn new(id: SidePanelId, widget: Box<dyn Component>) -> Self {
        Self { id, widget }
    }

    /// Allocate an unrequested hosted slot. Selection supplies its state before display.
    pub fn placeholder(id: SidePanelId) -> Self {
        Self::new(id, Box::new(Placeholder::new(id, None)))
    }

    /// Record what happened when the manager last tried to fill this panel.
    ///
    /// A no-op once a real box has been adopted: a placeholder that is not on
    /// screen has no business remembering anything, and rewriting state here
    /// would let a stale reason outlive the condition that produced it.
    pub fn set_placeholder_state(&mut self, state: PlaceholderState) {
        if self.has_content() {
            return;
        }
        if let Some(placeholder) = self.widget.as_any_mut().downcast_mut::<Placeholder>() {
            placeholder.state = Some(state);
        }
    }

    /// Whether a real box has been adopted into this panel yet.
    pub fn has_content(&self) -> bool {
        !self.widget.is_placeholder()
    }

    /// What this panel is saying while nothing has been adopted into it.
    ///
    /// None once a real box is mounted: the placeholder is off screen, so its
    /// last state no longer describes anything the reader can see.
    pub fn placeholder_state(&self) -> Option<&PlaceholderState> {
        self.widget
            .as_any()
            .downcast_ref::<Placeholder>()
            .and_then(|placeholder| placeholder.state.as_ref())
    }

    /// Hand the mounted component of an open box to this panel.
    pub fn adopt(&mut self, widget: Box<dyn Component>) {
        self.widget = widget;
    }

    /// Drop the adopted box and return to the unrequested placeholder.
    pub fn reset(&mut self) {
        self.widget = Box::new(Placeholder::new(self.id, None));
    }

    /// Mutate the adopted component, when it is of type `T`.
    ///
    /// The typed seam a surface's own state needs: the host holds a
    /// `Box<dyn Component>`, so a caller that knows the concrete type needs a
    /// way in that is checked by the compiler. `None` when the adopted
    /// component is a different type.
    pub fn with_widget_mut<T: Component + 'static, R>(
        &mut self,
        f: impl FnOnce(&mut T) -> R,
    ) -> Option<R> {
        self.widget.as_any_mut().downcast_mut::<T>().map(f)
    }
}

/// The verbs a hosted panel falls back to describing when its widget has no
/// keymap of its own.
///
/// Still a host-side guess, so `i act` stays here — but only as the fallback.
/// Every widget whose verbs can be wrong should answer
/// [`Component::keymap_hint`] instead, because this string cannot know what
/// `handle_key` dispatches, and it had `i` wrong for every box it described.
const GENERIC_KEYS: &str = "j/k scroll · i act";

impl SidePanel for HostPanel {
    fn id(&self) -> SidePanelId {
        self.id
    }

    /// The edge is the shared chrome's, and the name is the registry's, so a
    /// hosted panel indicates focus the same way a bespoke one does.
    fn render(&mut self, ctx: &mut PanelCtx<'_>, buf: &mut Buffer, area: Rect) {
        crate::panels::render_hosted(
            &mut *self.widget,
            buf,
            area,
            &ctx.theme,
            self.id.label(),
            ctx.focused,
        );
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        _action: Option<crate::input::InputAction>,
        _ctx: &mut PanelCtx<'_>,
    ) -> PanelKey {
        // The hosted widget owns its own keymap, and the host has already
        // answered the directional before a panel sees a key (see
        // `SidePanelHost::handle_key`). Everything that reaches here is the
        // widget's business, and it is consumed either way: a stray `j` must
        // never fall through to the composer and start an agent turn.
        match self.widget.handle_key(key) {
            Some(msg) => PanelKey::Intent(msg),
            None => PanelKey::Consumed,
        }
    }

    /// The hosted widget's own filter or input field keeps its space
    /// character; every other reading surface toggles the space menu.
    fn claims_space_text(&self, _ctx: &PanelCtx<'_>) -> bool {
        self.widget.claims_space_text()
    }

    /// The verbs this panel actually dispatches, named once by the widget.
    fn composer_hints(&self, hints: &PanelHints<'_>) -> Option<String> {
        // Nothing adopted, so there are no verbs to teach and no keys the user
        // could usefully press — and the panel cannot take the keyboard either
        // (`focus` refuses an empty panel, so `hints.focused` is never true
        // here), which is why this says nothing rather than naming the command
        // that would fill it. That line used to live in this branch and could
        // never render: advice about a surface you cannot enter is advice for
        // someone who is not there.
        if !self.has_content() {
            return None;
        }
        // The widget's own keymap, not a paraphrase of it. `/files` peeks
        // with `l`, expands with `enter` and pages with `^d`/`^u`, and none of
        // those are `i act`; a docked panel that advertised the generic line was
        // teaching the wrong keys for the one box whose keys cannot be guessed.
        let keys = self
            .widget
            .keymap_hint()
            .unwrap_or_else(|| GENERIC_KEYS.to_string());
        // Built through the one hint vocabulary rather than a `format!`
        // string: the separator, the lowercasing and the "whole parts only"
        // rule are `HintLine`'s, so a panel row cannot invent a second dialect
        // the vocabulary check would have to be taught about. `render(0)` is
        // unbounded because this is not a reserved row — the frame gives it the
        // column's width, and the composer row is the surface that must survive
        // a budget. `keys` stays one part: it is the widget's own keymap, and
        // splitting a string this function did not compose would guess at where
        // its pairs end.
        let mut line = HintLine::new();
        line.push(self.id.title(), "");
        if hints.focused {
            line.push(&keys, "").push("Shift+←", "back");
        } else {
            // The verbs are not live yet, so the line leads with the gesture
            // that makes them live. Placement-correct, because it is a different
            // key on every edge: `Shift+→` for the right column, `Shift+←` for
            // the left, `Shift+↓` for the bottom row.
            line.push(&format!("{} in", hints.enter_gesture()), "")
                .push(&keys, "");
        }
        Some(line.render(0))
    }
}

/// State recorded by the manager while a panel has no adopted box.
///
/// This is an input to the presentation body: an unrequested/idle panel is
/// not a state the panel may render.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaceholderState {
    /// A load started; the box opens through its own completion path.
    Loading,
    /// The panel cannot act without something the manager cannot supply.
    ///
    /// The reason is a *why*, never a command to go and run — that instruction
    /// is the toast's job, which is transient and already gone by the time the
    /// user looks at the column again.
    Cannot(&'static str),
    /// The load finished and the honest answer is that there is nothing to
    /// show within this named scope.
    Empty(&'static str),
    /// The load failed. The reason is the daemon's own words — a code and a
    /// message — so the presentation must retain which refusal happened.
    Failed(String),
}

/// The only body states a hosted panel can render.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PanelBody {
    /// A materialization attempt is in flight.
    Loading,
    /// A completed load returned no data in this scope.
    Empty { scope: &'static str },
    /// Loading was refused or failed, with the reason preserved.
    Failed { reason: String },
}

/// What is mounted when a panel has no adopted box.
///
/// The manager supplies an explicit state; the renderer never infers that an
/// absent widget means the panel is empty. An empty bordered box would be
/// indistinguishable from a rendering bug.
pub struct Placeholder {
    id: SidePanelId,
    state: Option<PlaceholderState>,
}

impl Placeholder {
    fn new(id: SidePanelId, state: Option<PlaceholderState>) -> Self {
        Self { id, state }
    }

    /// Headline plus explanation, in that order.
    fn lines(&self) -> Option<Vec<ratatui::text::Line<'static>>> {
        let body = match self.state.as_ref()? {
            PlaceholderState::Loading => PanelBody::Loading,
            PlaceholderState::Cannot(reason) => PanelBody::Failed {
                reason: (*reason).to_string(),
            },
            PlaceholderState::Empty(scope) => PanelBody::Empty { scope },
            PlaceholderState::Failed(reason) => PanelBody::Failed {
                reason: reason.clone(),
            },
        };
        let bold = Style::default().add_modifier(ratatui::style::Modifier::BOLD);
        Some(match body {
            PanelBody::Loading => vec![
                ratatui::text::Line::from(""),
                ratatui::text::Line::from(format!("Loading {}…", self.id.label())).style(bold),
                ratatui::text::Line::from(""),
                ratatui::text::Line::from("It opens here when it arrives."),
            ],
            PanelBody::Empty { scope } => vec![
                ratatui::text::Line::from(""),
                ratatui::text::Line::from("Nothing to show.").style(bold),
                ratatui::text::Line::from(""),
                ratatui::text::Line::from(scope),
            ],
            PanelBody::Failed { reason } => vec![
                ratatui::text::Line::from(""),
                ratatui::text::Line::from(format!("{} couldn't load.", self.id.label()))
                    .style(bold),
                ratatui::text::Line::from(""),
                ratatui::text::Line::from(reason),
            ],
        })
    }

    /// The body both render paths share. The difference is only who owns the
    /// border: the host owns it in a column, the widget owns it standalone.
    fn body(&self) -> Option<Paragraph<'static>> {
        self.lines().map(|lines| {
            Paragraph::new(lines)
                .alignment(ratatui::layout::Alignment::Center)
                .wrap(Wrap { trim: true })
        })
    }
}

impl Component for Placeholder {
    fn dialog_esc_disposition(&self) -> crate::components::component::DialogEscDisposition {
        crate::components::component::DialogEscDisposition::CloseInNormal
    }

    fn handle_key(&mut self, _key: KeyEvent) -> Option<TuiMsg> {
        // Nothing to act on. The host consumes the key either way.
        None
    }

    fn update(&mut self, _msg: TuiMsg) -> Option<TuiMsg> {
        None
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        // Standalone path only: a placeholder is never mounted as a modal
        // (`dialog_type` is `None`), so this exists to keep the component total
        // rather than to be a supported surface.
        let Some(body) = self.body() else {
            return;
        };
        frame.render_widget(
            body.block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(theme.border)),
            ),
            area,
        );
    }

    /// The host has already painted a border, a title, and the `●` focus
    /// marker into `area` by the time this runs, so painting another border
    /// over the same rect does not layer — it overwrites all three. That is
    /// why the host has its own seam for this and why the body is inset
    /// instead of framed.
    fn render_in_panel(&mut self, frame: &mut Frame, area: Rect, _theme: &Arc<Theme>) {
        let inner = area.inner(ratatui::layout::Margin::new(1, 1));
        if inner.width == 0 || inner.height == 0 {
            return;
        }
        if let Some(body) = self.body() {
            frame.render_widget(body, inner);
        }
    }

    fn dialog_type(&self) -> DialogType {
        // A placeholder is never mounted as a modal, so this value is only
        // ever read by the host's render path. `None` keeps it out of the
        // modal slot semantics entirely.
        DialogType::None
    }

    /// A placeholder is not a viewer box: it has nothing to dock *into*, and
    /// `docks_as_viewer` is also the host's "this key is mine" signal.
    fn docks_as_viewer(&self) -> bool {
        false
    }
}

/// Marker so [`HostPanel::has_content`] can tell a real box from a
/// placeholder without matching on the concrete type.
trait PlaceholderMarker {
    fn is_placeholder(&self) -> bool;
}

impl PlaceholderMarker for Box<dyn Component> {
    fn is_placeholder(&self) -> bool {
        self.as_any().downcast_ref::<Placeholder>().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A column big enough that the copy under test is not wrapped away.
    const AREA: Rect = Rect::new(0, 0, 44, 12);

    fn rendered(placeholder: &mut Placeholder, label: &str, focused: bool) -> String {
        let theme = Arc::new(Theme::default());
        let mut buf = Buffer::empty(AREA);
        crate::panels::render_hosted(placeholder, &mut buf, AREA, &theme, label, focused);
        (0..AREA.height)
            .map(|y| {
                (0..AREA.width)
                    .map(|x| {
                        buf.cell((x, y))
                            .map(|cell| cell.symbol().to_string())
                            .unwrap_or_default()
                    })
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The host's border and title are the panel's identity, and the `●` in
    /// that title plus the border colour are what tell a focused panel from an
    /// unfocused one. A placeholder that painted its own all-borders `Block`
    /// over the whole column destroyed all three at once.
    #[test]
    fn a_hosted_placeholder_keeps_the_panel_title_and_focus_dot() {
        for state in [
            PlaceholderState::Loading,
            PlaceholderState::Empty("the current project has no files"),
            PlaceholderState::Cannot("not available"),
            PlaceholderState::Failed("permission denied".to_string()),
        ] {
            let mut placeholder = Placeholder::new(SidePanelId::Files, Some(state.clone()));
            let text = rendered(&mut placeholder, SidePanelId::Files.label(), true);
            assert!(
                text.contains("Files ●"),
                "{state:?}: the panel title and its focus marker are the host's, not the widget's, got {text:?}"
            );
        }
    }

    /// The panel is already where it belongs: there is no box to move into
    /// it, and `Shift+←` means something else on every edge. Telling the user
    /// to leave the panel they are looking at, to run a `/` command, to press
    /// a key, and to come back was three instructions where the state was one
    /// sentence.
    #[test]
    fn a_hosted_placeholder_never_asks_the_user_to_go_and_come_back() {
        // The panels that cannot fill themselves from the manager are the ones
        // that used to be told to name a command. Their loaders are spelled
        // out here on purpose: the assertion is that the copy no longer
        // reaches for them, not that the registry still tracks them.
        let cases = [
            (SidePanelId::Memory, "/memory search"),
            (SidePanelId::Plan, "/plan"),
            (SidePanelId::Security, "/security-review-show"),
            (SidePanelId::ShellShow, "/shell list"),
        ];
        for (id, loader) in cases {
            for state in [
                PlaceholderState::Loading,
                PlaceholderState::Empty("the current project has no files"),
                PlaceholderState::Cannot("not available"),
                PlaceholderState::Failed("project closed".to_string()),
            ] {
                let mut placeholder = Placeholder::new(id, Some(state.clone()));
                let text = rendered(&mut placeholder, "x", false);
                assert!(
                    !text.contains("Shift+←"),
                    "{id:?}/{state:?} told the user to move a box that is already in place, got {text:?}"
                );
                assert!(
                    !text.contains("to open it"),
                    "{id:?}/{state:?} told the user to go run a command from the input box, got {text:?}"
                );
                assert!(
                    !text.contains(loader),
                    "{id:?}/{state:?} named its own loader instead of describing its state, got {text:?}"
                );
            }
        }
    }

    /// A body names loading, empty within a scope, or failure with its reason.
    #[test]
    fn a_declared_state_is_described_rather_than_denied() {
        let mut loading = Placeholder::new(SidePanelId::Goal, Some(PlaceholderState::Loading));
        let loading_text = rendered(&mut loading, SidePanelId::Goal.label(), false);
        assert!(
            loading_text.contains("Loading Goal"),
            "a load in flight must read as a load in flight, got {loading_text:?}"
        );

        let mut empty = Placeholder::new(
            SidePanelId::Files,
            Some(PlaceholderState::Empty("No files in the current project.")),
        );
        let empty_text = rendered(&mut empty, SidePanelId::Files.label(), false);
        assert!(empty_text.contains("Nothing to show."));
        assert!(empty_text.contains("No files in the current project."));

        let mut failed = Placeholder::new(
            SidePanelId::Memory,
            Some(PlaceholderState::Failed(
                "memory store unavailable".to_string(),
            )),
        );
        let failed_text = rendered(&mut failed, SidePanelId::Memory.label(), false);
        assert!(failed_text.contains("Memory couldn't load."));
        assert!(failed_text.contains("memory store unavailable"));

        let mut cannot = Placeholder::new(
            SidePanelId::Memory,
            Some(PlaceholderState::Cannot("memory search needs a query")),
        );
        let cannot_text = rendered(&mut cannot, SidePanelId::Memory.label(), false);
        assert!(cannot_text.contains("Memory couldn't load."));
        assert!(cannot_text.contains("memory search needs a query"));

        for text in [loading_text, empty_text, failed_text, cannot_text] {
            assert!(
                !text.contains("has nothing to show yet"),
                "a panel may not assert an absence it did not establish, got {text:?}"
            );
        }
    }
}
