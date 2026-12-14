//! Authorized read-only session observation.
//!
//! Daemon-owned canonical projections are the authority; this module is a
//! bounded frontend projection of the observer session plus the central
//! read-only input policy. The TUI owns no observation truth: every field
//! here is derived from an authorized `ProjectionSubscribe` /
//! `ProjectionResume` round-trip through `CoreClient`, keyed by canonical
//! `session_id`.
//!
//! Invariants:
//!
//! * One observed session at a time. Starting a new observation replaces
//!   (and must unsubscribe) the previous observer-owned subscription;
//!   observer disconnect tears down only the observer-owned subscription.
//! * Stale completions are dropped via per-observation `request_id` plus a
//!   global `reconnect_epoch`. Pre-reconnect completions fail closed.
//! * Unauthorized (`project_not_found`) and unsupported (old daemon)
//!   render identically as unavailable; cached observed state is cleared
//!   on authorization loss so hidden data is never rendered locally.
//! * Observer mode is explicitly read-only. Ordinary observer input
//!   (prompt submit, permission/question answers, steering, cancels,
//!   model/agent/provider changes, file/worktree/Git/job mutations)
//!   is rejected centrally via [`ObserverState::blocks_command`] and
//!   [`ObserverState::blocks_prompt_submit`]. The collaboration chat input
//!   seam ([`ObserverState::collaboration_input_placeholder`]) is a stable
//!   placeholder only; no chat storage lives here.
//! * Memory is bounded: session/project locators are validated
//!   (non-empty, <=128 bytes, no NUL/control); artifact/projection payloads
//!   are never stored here (they live in `ProjectionClientState` bounds).
//! * Raw terminal frames are never observation protocol; observation uses
//!   canonical snapshot/replay/live semantics with existing redaction and
//!   artifact bounds.

use codegg_protocol::projection::replay::{ProjectionCursor, ProjectionSubscriptionId};

/// Maximum locator bytes for an observed session/project id.
pub const MAX_OBSERVE_LOCATOR_LEN: usize = 128;

/// Presentation status for the observed session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObserveStatus {
    /// No observation active.
    Idle,
    /// Subscribe/resume in flight.
    Loading,
    /// Authorized live subscription (snapshot + replay/live tail).
    Live,
    /// Transport reconnect; resync required before live resumes.
    Reconnecting,
    /// Transient failure with resync flagged (stale view retained).
    Error,
    /// Authorization denied (`project_not_found`); indistinguishable from
    /// absent. No observed content retained.
    Denied,
    /// Daemon without projection support; observation unavailable.
    Unsupported,
}

/// One observed session target.
#[derive(Debug, Clone)]
pub struct ObservedTarget {
    /// Canonical project id (opaque, never interpreted as a path).
    pub project_id: String,
    /// Canonical session id under observation.
    pub session_id: String,
    /// Observer-owned daemon subscription id (cleared on stop/deny).
    pub subscription_id: Option<ProjectionSubscriptionId>,
    /// Last authoritative cursor (for resume/resync).
    pub cursor: Option<ProjectionCursor>,
    /// Last delivered event sequence (for lag display).
    pub last_delivered_seq: u64,
    /// Last acked sequence.
    pub last_acked_seq: u64,
    /// Current in-flight request id (0 when idle).
    pub current_request_id: u64,
    /// Whether a resync/re-fetch is required.
    pub needs_resync: bool,
    /// Bounded last error (secret-free, display-truncated).
    pub last_error: Option<String>,
    /// Presentation status.
    pub status: ObserveStatus,
}

/// Bounded observer-mode projection. Single target only.
#[derive(Debug, Default)]
pub struct ObserverState {
    target: Option<ObservedTarget>,
    /// Monotonic reconnect epoch. Bumped on transport reconnect so
    /// pre-reconnect completions are dropped.
    pub reconnect_epoch: u64,
    request_counter: u64,
}

fn valid_locator(value: &str) -> bool {
    if value.is_empty() || value.len() > MAX_OBSERVE_LOCATOR_LEN {
        return false;
    }
    !value.bytes().any(|b| b == 0 || b.is_ascii_control())
}

fn truncate_error(msg: &str) -> String {
    const MAX: usize = 256;
    if msg.len() <= MAX {
        return msg.to_string();
    }
    let mut cut = MAX;
    while cut > 0 && !msg.is_char_boundary(cut) {
        cut -= 1;
    }
    let mut out = String::with_capacity(cut + 1);
    out.push_str(&msg[..cut]);
    out.push('…');
    out
}

impl ObserverState {
    pub fn new() -> Self {
        Self::default()
    }

    /// `true` when an observation target is active (loading/live/error/
    /// reconnecting). Denied/unsupported/idle count as not observing for
    /// input-policy purposes once cleared; while a denied target is
    /// retained for display, input remains blocked until `stop`.
    pub fn is_observing(&self) -> bool {
        self.target.is_some()
    }

    /// `true` when the observer holds a live subscription.
    pub fn is_live(&self) -> bool {
        matches!(
            self.target.as_ref().map(|t| t.status),
            Some(ObserveStatus::Live)
        )
    }

    pub fn target(&self) -> Option<&ObservedTarget> {
        self.target.as_ref()
    }

    pub fn observed_session_id(&self) -> Option<&str> {
        self.target.as_ref().map(|t| t.session_id.as_str())
    }

    pub fn observed_project_id(&self) -> Option<&str> {
        self.target.as_ref().map(|t| t.project_id.as_str())
    }

    pub fn subscription_id(&self) -> Option<&ProjectionSubscriptionId> {
        self.target
            .as_ref()
            .and_then(|t| t.subscription_id.as_ref())
    }

    pub fn cursor(&self) -> Option<&ProjectionCursor> {
        self.target.as_ref().and_then(|t| t.cursor.as_ref())
    }

    /// Begin observing `session_id` in `project_id`. Returns the request id
    /// the completion must echo, or `None` when the locator is invalid
    /// (fail closed, no state change). Replaces any existing target; the
    /// caller MUST unsubscribe the previous observer-owned subscription
    /// before or immediately after calling this (teardown is owned by the
    /// command layer, not the reducer).
    pub fn begin_observe(&mut self, project_id: &str, session_id: &str) -> Option<u64> {
        if !valid_locator(project_id) || !valid_locator(session_id) {
            return None;
        }
        self.request_counter = self.request_counter.saturating_add(1);
        let request_id = self.request_counter;
        self.target = Some(ObservedTarget {
            project_id: project_id.to_string(),
            session_id: session_id.to_string(),
            subscription_id: None,
            cursor: None,
            last_delivered_seq: 0,
            last_acked_seq: 0,
            current_request_id: request_id,
            needs_resync: false,
            last_error: None,
            status: ObserveStatus::Loading,
        });
        Some(request_id)
    }

    pub fn request_matches(
        &self,
        request_id: u64,
        project_id: &str,
        session_id: &str,
        reconnect_epoch: u64,
    ) -> bool {
        reconnect_epoch == self.reconnect_epoch
            && self.target.as_ref().is_some_and(|target| {
                target.current_request_id == request_id
                    && target.project_id == project_id
                    && target.session_id == session_id
            })
    }

    /// Apply an authorized subscribe completion. Drops stale completions
    /// (wrong request id, wrong epoch, or project/session mismatch).
    pub fn apply_subscribed(
        &mut self,
        request_id: u64,
        project_id: &str,
        session_id: &str,
        subscription_id: ProjectionSubscriptionId,
        cursor: ProjectionCursor,
        reconnect_epoch: u64,
    ) -> bool {
        if !self.request_matches(request_id, project_id, session_id, reconnect_epoch)
            || subscription_id.as_str().is_empty()
            || cursor.stream_id.as_str().is_empty()
        {
            return false;
        }
        let Some(target) = self.target.as_mut() else {
            return false;
        };
        target.subscription_id = Some(subscription_id);
        target.cursor = Some(cursor);
        target.last_delivered_seq = target.cursor.as_ref().map_or(0, |cursor| cursor.event_seq);
        target.current_request_id = 0;
        target.needs_resync = false;
        target.last_error = None;
        target.status = ObserveStatus::Live;
        true
    }

    /// Apply a resume/replay continuation. Updates the cursor and delivery
    /// watermark; drops stale completions identically to subscribe.
    pub fn apply_resumed(
        &mut self,
        request_id: u64,
        project_id: &str,
        session_id: &str,
        subscription_id: ProjectionSubscriptionId,
        cursor: ProjectionCursor,
        last_delivered_seq: u64,
        reconnect_epoch: u64,
    ) -> bool {
        if !self.request_matches(request_id, project_id, session_id, reconnect_epoch)
            || subscription_id.as_str().is_empty()
            || cursor.stream_id.as_str().is_empty()
            || cursor.event_seq != last_delivered_seq
        {
            return false;
        }
        let Some(target) = self.target.as_mut() else {
            return false;
        };
        target.subscription_id = Some(subscription_id);
        target.cursor = Some(cursor);
        target.last_delivered_seq = last_delivered_seq;
        target.current_request_id = 0;
        target.needs_resync = false;
        target.last_error = None;
        target.status = ObserveStatus::Live;
        true
    }

    pub fn note_event(
        &mut self,
        subscription_id: &ProjectionSubscriptionId,
        stream_id: &codegg_protocol::projection::replay::ProjectionStreamId,
        event_seq: u64,
    ) -> bool {
        let Some(target) = self.target.as_mut() else {
            return false;
        };
        if target.status != ObserveStatus::Live
            || target.subscription_id.as_ref() != Some(subscription_id)
        {
            return false;
        }
        let Some(cursor) = target.cursor.as_mut() else {
            return false;
        };
        if &cursor.stream_id != stream_id || event_seq <= cursor.event_seq {
            return false;
        }
        cursor.event_seq = event_seq;
        target.last_delivered_seq = event_seq;
        true
    }
    /// Apply an authorization denial (`project_not_found`). Clears
    /// subscription/cursor so no observed content is retained; the target
    /// shell is retained in `Denied` state so the banner can explain
    /// without leaking existence (identical rendering to absent).
    pub fn apply_denied(
        &mut self,
        request_id: u64,
        session_id: &str,
        reconnect_epoch: u64,
    ) -> bool {
        if reconnect_epoch != self.reconnect_epoch {
            return false;
        }
        let Some(target) = self.target.as_mut() else {
            return false;
        };
        if target.current_request_id != request_id {
            return false;
        }
        if target.session_id != session_id {
            return false;
        }
        target.subscription_id = None;
        target.cursor = None;
        target.current_request_id = 0;
        target.needs_resync = false;
        target.last_error = None;
        target.status = ObserveStatus::Denied;
        true
    }

    /// Apply a transient failure. Retains the last cursor (when present)
    /// and flags resync; drops stale completions.
    pub fn apply_error(
        &mut self,
        request_id: u64,
        session_id: &str,
        error: String,
        unsupported: bool,
        reconnect_epoch: u64,
    ) -> bool {
        if reconnect_epoch != self.reconnect_epoch {
            return false;
        }
        let Some(target) = self.target.as_mut() else {
            return false;
        };
        if target.current_request_id != request_id {
            return false;
        }
        if target.session_id != session_id {
            return false;
        }
        target.current_request_id = 0;
        if unsupported {
            target.subscription_id = None;
            target.cursor = None;
            target.needs_resync = false;
            target.last_error = None;
            target.status = ObserveStatus::Unsupported;
        } else {
            target.status = ObserveStatus::Error;
            target.last_error = Some(truncate_error(&error));
            target.needs_resync = true;
        }
        true
    }

    /// Flag the active observation for resync (reconnect, lag, or hint).
    /// Returns `true` when the caller should issue a resume/re-fetch.
    /// Coalesces while loading (no fetch storm).
    pub fn note_resync(&mut self) -> bool {
        let Some(target) = self.target.as_mut() else {
            return false;
        };
        if target.status == ObserveStatus::Loading {
            return false;
        }
        if matches!(
            target.status,
            ObserveStatus::Denied | ObserveStatus::Unsupported
        ) {
            return false;
        }
        target.needs_resync = true;
        if target.status == ObserveStatus::Live {
            target.status = ObserveStatus::Reconnecting;
        }
        true
    }

    /// Begin a resume/re-fetch for the active target. Returns the request
    /// id the completion must echo, or `None` when no target is active or
    /// a fetch is already in flight.
    pub fn begin_resume(&mut self) -> Option<(u64, String, Option<ProjectionCursor>)> {
        let target = self.target.as_mut()?;
        if target.current_request_id != 0 {
            return None;
        }
        if matches!(
            target.status,
            ObserveStatus::Denied | ObserveStatus::Unsupported
        ) {
            return None;
        }
        self.request_counter = self.request_counter.saturating_add(1);
        let request_id = self.request_counter;
        target.current_request_id = request_id;
        target.status = ObserveStatus::Loading;
        target.needs_resync = false;
        Some((request_id, target.session_id.clone(), target.cursor.clone()))
    }

    /// Transport reconnect: bump the epoch, drop in-flight bindings, and
    /// flag the target for resync. Stale presentation is replaced by the
    /// next authoritative snapshot/replay; nothing is fabricated.
    pub fn on_reconnect(&mut self) -> u64 {
        self.reconnect_epoch = self.reconnect_epoch.saturating_add(1);
        if let Some(target) = self.target.as_mut() {
            target.current_request_id = 0;
            if matches!(
                target.status,
                ObserveStatus::Live | ObserveStatus::Error | ObserveStatus::Reconnecting
            ) {
                target.needs_resync = true;
                target.status = ObserveStatus::Reconnecting;
            }
        }
        self.reconnect_epoch
    }

    /// Stop observing. Clears the target so hidden data is never rendered
    /// from a local cache. Returns the observer-owned subscription id (when
    /// present) so the caller can issue the authoritative unsubscribe.
    pub fn stop(&mut self) -> Option<ProjectionSubscriptionId> {
        self.target.take().and_then(|t| t.subscription_id)
    }

    /// Clear on authorization loss (project switch, sign-out). Identical to
    /// `stop` but discards the subscription id without use (the daemon
    /// already revoked delivery; the caller MUST still attempt unsubscribe
    /// best-effort when an id was present — use `stop` when the id is
    /// needed).
    pub fn clear(&mut self) {
        self.target = None;
    }

    /// Explicit read-only banner for the observed session. `None` when not
    /// observing. Never carries prompts, file content, or secrets — only
    /// the opaque session locator and coarse status.
    pub fn banner_line(&self) -> Option<String> {
        let target = self.target.as_ref()?;
        let state = match target.status {
            ObserveStatus::Idle => "idle",
            ObserveStatus::Loading => "connecting…",
            ObserveStatus::Live => "live",
            ObserveStatus::Reconnecting => "reconnecting…",
            ObserveStatus::Error => "stale — refresh to resync",
            ObserveStatus::Denied => "unavailable",
            ObserveStatus::Unsupported => "unavailable",
        };
        Some(format!(
            "👁 OBSERVING {} (read-only) · {}",
            truncate_session(&target.session_id),
            state
        ))
    }

    /// Collaboration input seam (project-collaboration consumes
    /// this). Bare observer insert-mode input routes to project chat via
    /// `crate::commands::chat::route_observer_insert_to_chat`; this
    /// returns the stable user-facing fallback explaining that observer
    /// input is not sent as a turn, used only when no project is
    /// available for chat routing. The text is bounded and secret-free.
    pub fn collaboration_input_placeholder(&self) -> Option<String> {
        let target = self.target.as_ref()?;
        Some(format!(
            "Observer mode is read-only — input for {} was not sent as a turn. Bare text goes to project chat; use /stop-observing to resume control.",
            truncate_session(&target.session_id)
        ))
    }

    /// Central read-only policy: `true` when `command` (slash name without
    /// args, case-insensitive, leading `/` optional) MUST be rejected while
    /// observing. When not observing, nothing is blocked. The allowlist is
    /// intentionally narrow (fail closed); every control/mutation family is
    /// denied by default.
    pub fn blocks_command(&self, command: &str) -> bool {
        if !self.is_observing() {
            return false;
        }
        // While denied/unsupported the shell is retained for display but
        // input stays blocked until an explicit stop (prevents confused
        // control attempts against an unavailable target).
        !is_observer_allowed_command(command)
    }

    /// `true` when prompt submit (Enter) MUST be rejected while observing.
    /// Ordinary observer input causes no mutation/control; the caller
    /// should surface [`Self::collaboration_input_placeholder`].
    pub fn blocks_prompt_submit(&self) -> bool {
        self.is_observing()
    }

    /// `true` when permission/question answers MUST be rejected while
    /// observing. Observers can view pending counts via the projection
    /// summary but can never answer for the target session.
    pub fn blocks_permission_response(&self) -> bool {
        self.is_observing()
    }
}

fn truncate_session(session_id: &str) -> String {
    const MAX: usize = 24;
    if session_id.len() <= MAX {
        return session_id.to_string();
    }
    let mut cut = MAX;
    while cut > 0 && !session_id.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}…", &session_id[..cut])
}

/// Narrow read-only allowlist for observer mode. Everything not listed is
/// blocked (fail closed). Names are normalized (trimmed, leading `/`
/// stripped, lowercased) before comparison.
pub fn is_observer_allowed_command(command: &str) -> bool {
    let mut tokens = command.trim().trim_start_matches('/').split_whitespace();
    let normalized = tokens.next().unwrap_or("").to_lowercase();
    let tail = tokens.collect::<Vec<_>>().join(" ").to_lowercase();
    let form = if normalized == "lsp" {
        crate::command_route::split_form("lsp", &tail).0.to_string()
    } else {
        tail.split_whitespace()
            .next()
            .unwrap_or_default()
            .to_string()
    };
    // Command ids are folded into families whose forms mix inspection and
    // mutation. Match each folded id on its **form** so a family cannot widen
    // observer authority: only previously allowed forms remain allowed, and
    // bare or undeclared forms stay blocked.
    //
    // `/lsp` folded seventeen ids; the allowlist follows the full declared
    // path so a read-only group sibling cannot widen observer authority.
    // `/review-change` keeps `patch` for the diff route and the
    // `Dialog::Review` row (`files`), and keeps its `<preview-id>` default
    // blocked because `/review-change` was never allowed here.
    // `/security-review` exposes `show` for the result panel and keeps
    // its start and cancel forms blocked.
    let folded = match normalized.as_str() {
        // The `lsp` id's name and id are the same, so the form is the only
        // thing to read.
        "lsp" => Some(matches!(
            form.as_str(),
            "status"
                | "servers"
                | "capabilities"
                | "errors"
                | "root"
                | "cache status"
                | "context diagnostics"
        )),
        // What the user types is the registry name or its alias, not the
        // catalog id, so both spellings of the one `review` id are matched.
        "review-change" | "preview-review" => Some(matches!(form.as_str(), "patch" | "files")),
        "security-review" => Some(form == "show"),
        "terminal" => Some(matches!(form.as_str(), "list" | "show")),
        "chat" => Some(
            form.is_empty()
                || matches!(
                    form.as_str(),
                    "actions" | "history" | "read" | "send" | "sync"
                ),
        ),
        "shell" => Some(matches!(form.as_str(), "list" | "show" | "expand")),
        "memory" => Some(matches!(form.as_str(), "" | "list" | "search")),
        "habit" => Some(matches!(form.as_str(), "" | "ready")),
        "plugin" => Some(matches!(form.as_str(), "" | "info" | "doctor")),
        "research" => Some(matches!(form.as_str(), "open" | "runs" | "show")),
        // The fold moved the refresh under `/models`. Only the refresh form
        // was ever allowed here, so the bare picker stays blocked.
        "models" => Some(form == "refresh"),
        // `/tool` folds the two diagnostics. Only the backends read was ever
        // allowed here, and the bare placeholder stays blocked with every
        // other undeclared form.
        "tool" => Some(form == "backends"),
        // `/edit` is a mutation family. `checkpoints` is a read, but no
        // `/edit` form was allowed here before, so none is now: the fold may
        // not widen observer authority.
        _ => None,
    };
    if let Some(allowed) = folded {
        return allowed;
    }
    matches!(
        normalized.as_str(),
        // Observer lifecycle itself.
        "observe" | "watch" | "stop-observing" | "unwatch" |
        // Project chat. Read/write through the
        // daemon-authorized `chat.v1` surface only; never session control.
        // Structured actions are explicit typed operations through
        // the same gate plus the ordinary semantic capability
        // (`agent.delegate` / `job.submit` / `session.read`); the daemon
        // denies callers lacking the capability and creates nothing.
        // Free text never becomes an action: only these explicit
        // Help/status/navigation (read-only).
        "help" | "status" | "sessions" | "resume" | "continue" |
        "collaborators" | "presence" | "team" |
        "context" | "cost" | "usage" | "stats" | "state" |
        "search" | "timeline" | "export" |
        "timestamps" | "toggle-timestamps" |
        "tui" | "fullscreen" | "themes" | "theme" | "keybinds" |
        "tts" | "voice" |
        "doctor" | "tree" |
        // Read-only tool inspection and the surviving aliases of `/plugin`.
        "plugin-list" | "plugin-ls" |
        // `/tui-stats` is an alias of `/stats`, so it is still
        // a spelling an observer can type.
        "tui-stats" |
        // A read-only operator read of remote node host
        // telemetry. It observes hosts; it creates no work.
        "nodes"
    )
}

/// Human-readable denial for blocked observer commands. Bounded and
/// secret-free; directs to `/stop-observing` and the project chat seam.
pub fn observer_blocked_message(command: &str) -> String {
    format!(
        "Observer mode is read-only — /{0} is disabled while observing. Use /stop-observing to resume control.",
        command
            .trim()
            .trim_start_matches('/')
            .split_whitespace()
            .next()
            .unwrap_or("command")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sub_id(id: &str) -> ProjectionSubscriptionId {
        ProjectionSubscriptionId::new(id)
    }

    fn cursor(stream: &str, seq: u64) -> ProjectionCursor {
        ProjectionCursor {
            stream_id: codegg_protocol::projection::replay::ProjectionStreamId(format!(
                "stream-{stream}"
            )),
            event_seq: seq,
            projection_version: 1,
        }
    }

    #[test]
    fn begin_rejects_invalid_locators() {
        let mut state = ObserverState::new();
        assert!(state.begin_observe("", "s1").is_none());
        assert!(state.begin_observe("p1", "").is_none());
        assert!(state.begin_observe("p1", "a\0b").is_none());
        assert!(state.begin_observe("p1", "a\nb").is_none());
        assert!(!state.is_observing());
    }

    #[test]
    fn subscribe_round_trip_with_stale_guards() {
        let mut state = ObserverState::new();
        let req = state.begin_observe("proj-1", "sess-1").unwrap();
        let epoch = state.reconnect_epoch;
        // Wrong session mismatch drops.
        assert!(!state.apply_subscribed(
            req,
            "proj-1",
            "sess-other",
            sub_id("sub-1"),
            cursor("a", 10),
            epoch
        ));
        assert!(!state.is_live());
        // Wrong epoch drops.
        assert!(!state.apply_subscribed(
            req,
            "proj-1",
            "sess-1",
            sub_id("sub-1"),
            cursor("a", 10),
            epoch + 1
        ));
        // Correct applies.
        assert!(state.apply_subscribed(
            req,
            "proj-1",
            "sess-1",
            sub_id("sub-1"),
            cursor("a", 10),
            epoch
        ));
        assert!(state.is_live());
        assert!(state.banner_line().unwrap().contains("sess-1"));
    }

    #[test]
    fn denied_clears_subscription_and_blocks_input() {
        let mut state = ObserverState::new();
        let req = state.begin_observe("proj-1", "sess-1").unwrap();
        let epoch = state.reconnect_epoch;
        assert!(state.apply_denied(req, "sess-1", epoch));
        assert!(state.is_observing());
        assert!(state.subscription_id().is_none());
        assert!(state.cursor().is_none());
        assert!(state.blocks_prompt_submit());
        assert!(state.blocks_permission_response());
        assert!(state.blocks_command("/turn"));
        assert!(state.collaboration_input_placeholder().is_some());
    }

    #[test]
    fn lsp_observer_allowlist_resolves_full_paths_without_widening_groups() {
        for allowed in [
            "/lsp status",
            "/lsp servers",
            "/lsp capabilities rust-analyzer",
            "/lsp errors rust-analyzer",
            "/lsp root src/lib.rs",
            "/lsp cache status",
            "/lsp context diagnostics src/lib.rs",
        ] {
            assert!(
                is_observer_allowed_command(allowed),
                "read-only LSP path {allowed} remains allowed"
            );
        }
        for blocked in [
            "/lsp cache clear",
            "/lsp repair local src/lib.rs",
            "/lsp repair test tests/example.rs",
            "/lsp repair cross src/lib.rs tests/example.rs",
            "/lsp restart rust-analyzer",
            "/lsp stop rust-analyzer",
            "/lsp review file src/lib.rs",
            "/lsp cache",
            "/lsp repair",
            "/lsp review",
            "/lsp unknown",
        ] {
            assert!(
                !is_observer_allowed_command(blocked),
                "mutating, grouped, or undeclared LSP path {blocked} stays blocked"
            );
        }
    }

    #[test]
    fn read_only_policy_blocks_every_control_family() {
        let mut state = ObserverState::new();
        assert!(!state.blocks_command("/help"));
        let _ = state.begin_observe("p1", "s1").unwrap();
        // Allowed read-only sample.
        for allowed in [
            "/help",
            "/status",
            "/sessions",
            "/collaborators",
            "/observe",
            "/stop-observing",
            "/context",
            "/search",
            "/review-change patch",
            "/preview-review files",
            "/security-review show",
            "/shell list",
            "/shell show 42",
            "/shell expand 42 stdout",
            "/terminal list",
            "/terminal show h-1",
            "/chat",
            "/chat actions",
            "/chat history",
            "/chat read",
            "/chat send hello",
            "/chat sync",
            "/memory",
            "/memory list namespace",
            "/memory search query",
            "/habit",
            "/habit ready",
            "/plugin",
            "/plugin info",
            "/plugin doctor",
            "/research open run-1",
            "/research runs",
            "/research show run-1",
            "/tool backends",
        ] {
            assert!(
                !state.blocks_command(allowed),
                "should allow {allowed} while observing"
            );
        }
        // Every control family from the plan must be blocked.
        for blocked in [
            // Turn steering/cancel + prompt submit.
            "/turn",
            "turn_submit",
            "session_prompt_submit",
            "turn_steer",
            "turn_cancel",
            // Permission/question answers.
            "permission_respond",
            "question_respond",
            "/permission",
            // Shared-session control handoff (every subcommand,
            // including read-only get: observers already see the
            // controller through the session projection).
            "/control",
            "control",
            "session_control_get",
            "session_control_request",
            "session_control_transfer",
            "session_control_release",
            "session_control_takeover",
            // Model/provider/agent settings.
            "/models",
            "/agents",
            "/connections",
            "/connect",
            // Session mutations.
            "/new",
            "/rename",
            "/share",
            "/delete",
            "/compact",
            "/undo",
            "/goal",
            "/plan",
            // File/worktree mutations.
            "/revert",
            "/worktree",
            "/edit undo",
            "/edit reapply",
            "/edit checkpoints",
            "/tool contracts",
            "/shell kill 42",
            "/shell",
            "/terminal",
            "/terminal focus h-1",
            "/terminal attach h-1",
            "/terminal resume",
            "/terminal send h-1 text",
            "/chat reply",
            "/memory forget mem-1",
            "/memory consolidate",
            "/memory remember text",
            "/habit dismiss h-1",
            "/plugin disable sample",
            "/plugin remove sample",
            "/model",
            "/research",
            // The two review folds keep only the forms their pre-fold
            // allowlist named, so the default form and the start/cancel
            // forms are the ones that must block.
            "/review-change",
            "/review-change preview-1",
            "/security-review",
            "/security-review cancel",
            // Git-adjacent mutations via agent templates.
            "/pr",
            "/issue",
            // Jobs/schedules.
            "/loop",
            "/test",
            // Shell/terminal control.
            "/shell rerun 42",
            // Plugin/policy mutations.
            "/plugin enable sample",
            "/plugin install sample",
            // Interactive process control.
        ] {
            assert!(
                state.blocks_command(blocked),
                "must block {blocked} while observing"
            );
        }
        assert!(state.blocks_prompt_submit());
        assert!(state.blocks_permission_response());
    }

    #[test]
    fn reconnect_bumps_epoch_and_flags_resync() {
        let mut state = ObserverState::new();
        let req = state.begin_observe("p1", "s1").unwrap();
        let epoch = state.reconnect_epoch;
        assert!(state.apply_subscribed(req, "p1", "s1", sub_id("sub-1"), cursor("a", 5), epoch));
        let new_epoch = state.on_reconnect();
        assert_eq!(new_epoch, epoch + 1);
        // Stale completion with old epoch drops.
        let stale_req = 999;
        assert!(!state.apply_subscribed(
            stale_req,
            "p1",
            "s1",
            sub_id("sub-2"),
            cursor("a", 6),
            epoch
        ));
        // Resume path works on the new epoch.
        let resume_req = state.begin_resume().map(|(id, _, _)| id).unwrap();
        assert!(state.apply_resumed(
            resume_req,
            "p1",
            "s1",
            sub_id("sub-1"),
            cursor("a", 7),
            7,
            new_epoch
        ));
        assert!(state.is_live());
    }

    #[test]
    fn stop_clears_without_leak() {
        let mut state = ObserverState::new();
        let req = state.begin_observe("p1", "s1").unwrap();
        let epoch = state.reconnect_epoch;
        assert!(state.apply_subscribed(req, "p1", "s1", sub_id("sub-1"), cursor("a", 1), epoch));
        let owned = state.stop();
        assert_eq!(owned.unwrap().as_str(), "sub-1");
        assert!(!state.is_observing());
        assert!(state.banner_line().is_none());
        assert!(!state.blocks_prompt_submit());
    }

    #[test]
    fn banner_never_carries_content() {
        let mut state = ObserverState::new();
        let req = state.begin_observe("p1", "sess-abc").unwrap();
        let epoch = state.reconnect_epoch;
        assert!(state.apply_subscribed(req, "p1", "sess-abc", sub_id("s"), cursor("a", 1), epoch));
        let banner = state.banner_line().unwrap();
        assert!(banner.contains("OBSERVING"));
        assert!(banner.contains("read-only"));
        assert!(!banner.contains("token"));
        assert!(!banner.contains("secret"));
    }
}
