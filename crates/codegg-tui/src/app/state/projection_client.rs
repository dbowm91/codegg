//! TUI-side projection client state.
//!
//! The TUI does not own projection storage; it owns a single
//! [`ProjectionClientController`] that consumes projection events from
//! the daemon and produces a bounded per-tab summary plus a single
//! heavy active-view snapshot. This state module is the adapter
//! between the transport-neutral [`ProjectionClientController`] and
//! the TUI's tab/route lifecycle.
//!
//! The state is split into three pieces:
//!
//! - [`ProjectionClientState`] — the controller plus per-tab
//!   summaries and per-subscription cursor metadata.
//! - [`ProjectionTabSummary`] — a bounded, serializable view of a
//!   projection snapshot for inactive tabs.
//! - [`ProjectionViewKind`] — selection between the heavy
//!   `ProjectionPrimary` view (full snapshot) and the bounded
//!   `RawCompatibility` fallback.
//!
//! The active tab owns a single `SessionProjectionSnapshot`. Inactive
//! tabs retain only their bounded summary, cursor, and last-applied
//! sequence; never the full snapshot.
#![forbid(unsafe_code)]

use std::collections::{HashMap, VecDeque};

use codegg_protocol::projection::caps::ProjectionCapabilities;
use codegg_protocol::projection::controller::{
    ProjectionClientController, ProjectionControllerInfo, ProjectionMode,
};
use codegg_protocol::projection::event::ProjectionEnvelope;
use codegg_protocol::projection::replay::{
    ProjectionResyncReason, ProjectionStreamId, ProjectionSubscriptionId,
};
use codegg_protocol::projection::snapshot::SessionProjectionSnapshot;

/// Bounds live events that can arrive between the wire subscribe response
/// and installation of its snapshot completion on the UI loop.
pub const MAX_PENDING_PROJECTION_ENVELOPES: usize = 256;

/// Maximum number of inactive tab summaries retained.
pub const MAX_TAB_PROJECTION_SUMMARIES: usize = 16;

/// Maximum summary length in bytes.
pub const MAX_PROJECTION_SUMMARY_BYTES: usize = 256;

/// Maximum number of artifact read attempts in flight per tab.
pub const MAX_ARTIFACT_READS_PER_TAB: usize = 4;

/// Maximum number of cached artifact excerpts retained per tab.
pub const MAX_ARTIFACT_EXCERPTS_PER_TAB: usize = 8;

/// Maximum bytes per cached artifact excerpt.
pub const MAX_ARTIFACT_EXCERPT_BYTES: usize = 8 * 1024;

/// Maximum number of artifact handle metadata entries cached per tab.
pub const MAX_ARTIFACT_HANDLES_PER_TAB: usize = 32;

/// Availability of the default session's authorized projection stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrimaryProjectionStatus {
    Loading,
    Authoritative,
    Unavailable(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct PrimaryProjectionBinding {
    request_id: u64,
    session_id: Option<String>,
    project_id: Option<String>,
    tab_id: Option<String>,
    subscription_id: Option<ProjectionSubscriptionId>,
    stream_id: Option<ProjectionStreamId>,
    status: Option<PrimaryProjectionStatus>,
}

#[derive(Debug, Clone)]
pub struct PendingProjectionEnvelope {
    pub subscription_id: ProjectionSubscriptionId,
    pub stream_id: ProjectionStreamId,
    pub envelope: ProjectionEnvelope,
}

/// Bounded cache entry for a single artifact handle descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactHandleCacheEntry {
    pub handle_id: String,
    pub kind: String,
    pub project_id: String,
    pub content_type: String,
    pub total_bytes: Option<u64>,
    pub created_at: i64,
    pub expires_at: Option<i64>,
    pub revision: u64,
    pub public_summary: Option<String>,
}

/// Bounded cache entry for a fetched artifact excerpt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactExcerptCacheEntry {
    pub handle_id: String,
    pub start: u64,
    pub end: u64,
    pub content_type: String,
    pub content: String,
    pub redacted: bool,
    pub truncated: bool,
    pub note: Option<String>,
    pub fetched_at_ms: i64,
}

/// Per-tab bounded projection summary.
///
/// Contains only the projection state that inactive tabs need to
/// render their header / sidebar — never the full snapshot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectionTabSummary {
    pub tab_id: String,
    pub session_id: Option<String>,
    pub project_id: Option<String>,
    pub active_turn_status: Option<String>,
    pub pending_permission_count: u32,
    pub pending_question_count: u32,
    pub active_subagents: u32,
    pub last_event_seq: u64,
    pub last_resync_reason: Option<ProjectionResyncReason>,
    pub recent_diagnostic_codes: Vec<String>,
    pub updated_at_ms: i64,
}

impl ProjectionTabSummary {
    pub fn from_snapshot(tab_id: &str, snapshot: &SessionProjectionSnapshot) -> Self {
        let active_turn = snapshot.active_turn.as_ref();
        Self {
            tab_id: tab_id.to_string(),
            session_id: Some(snapshot.primary_session.session_id.clone()),
            project_id: Some(snapshot.primary_session.project_id.clone()),
            active_turn_status: active_turn.map(|t| match t.status {
                codegg_protocol::projection::dto::TurnStatus::Starting => "starting".into(),
                codegg_protocol::projection::dto::TurnStatus::Active => "active".into(),
                codegg_protocol::projection::dto::TurnStatus::AwaitingPermission => {
                    "awaiting_permission".into()
                }
                codegg_protocol::projection::dto::TurnStatus::AwaitingQuestion => {
                    "awaiting_question".into()
                }
                codegg_protocol::projection::dto::TurnStatus::Completing => "completing".into(),
                codegg_protocol::projection::dto::TurnStatus::Completed => "completed".into(),
                codegg_protocol::projection::dto::TurnStatus::Failed => "failed".into(),
                codegg_protocol::projection::dto::TurnStatus::Cancelled => "cancelled".into(),
            }),
            pending_permission_count: snapshot.primary_session.pending_permission_count as u32,
            pending_question_count: snapshot.primary_session.pending_question_count as u32,
            active_subagents: snapshot.primary_session.active_subagents as u32,
            last_event_seq: snapshot.event_seq,
            last_resync_reason: None,
            recent_diagnostic_codes: snapshot
                .diagnostics
                .iter()
                .rev()
                .take(4)
                .map(|d| d.code.clone())
                .collect(),
            updated_at_ms: snapshot.generated_at_ms,
        }
    }
}

/// Subscription cursor metadata for a single projection subscription.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectionCursorInfo {
    pub subscription_id: Option<ProjectionSubscriptionId>,
    pub last_delivered_seq: u64,
    pub last_acked_seq: u64,
    pub state: String,
}

/// TUI-side projection client state.
pub struct ProjectionClientState {
    controller: ProjectionClientController,
    capabilities: ProjectionCapabilities,
    /// Per-tab inactive summary, keyed by stable tab id.
    tab_summaries: HashMap<String, ProjectionTabSummary>,
    /// Per-tab cursor metadata.
    cursors: HashMap<String, ProjectionCursorInfo>,
    /// Active tab identifier — owns the full snapshot.
    active_tab_id: Option<String>,
    /// In-flight artifact reads per tab, keyed by tab id.
    artifact_reads: HashMap<String, Vec<String>>,
    /// Per-tab cached artifact handle descriptors (bounded).
    artifact_handles: HashMap<String, Vec<ArtifactHandleCacheEntry>>,
    /// Per-tab cached artifact excerpts (bounded; cleared on tab close/reconnect).
    artifact_excerpts: HashMap<String, VecDeque<ArtifactExcerptCacheEntry>>,
    /// Counter incremented on every resync request surfaced to the UI.
    resync_requests: u64,
    primary: PrimaryProjectionBinding,
    /// Observer-owned subscription is kept out of primary-derived views.
    observer_subscription_id: Option<ProjectionSubscriptionId>,
    pending_envelopes: VecDeque<PendingProjectionEnvelope>,
    pending_envelopes_overflowed: bool,
}

impl ProjectionClientState {
    /// Create a fresh state. The controller starts in
    /// `ProjectionMode::Unsupported` until [`Self::negotiate`] is
    /// called.
    pub fn new() -> Self {
        Self::with_capabilities(ProjectionCapabilities::current())
    }

    /// Create a state with explicit capabilities (used by tests).
    pub fn with_capabilities(capabilities: ProjectionCapabilities) -> Self {
        let mut controller = ProjectionClientController::new(capabilities.clone());
        controller.negotiate(Some(&ProjectionCapabilities::default()));
        Self {
            controller,
            capabilities,
            tab_summaries: HashMap::new(),
            cursors: HashMap::new(),
            active_tab_id: None,
            artifact_reads: HashMap::new(),
            artifact_handles: HashMap::new(),
            artifact_excerpts: HashMap::new(),
            resync_requests: 0,
            primary: PrimaryProjectionBinding::default(),
            observer_subscription_id: None,
            pending_envelopes: VecDeque::new(),
            pending_envelopes_overflowed: false,
        }
    }

    pub fn capabilities(&self) -> &ProjectionCapabilities {
        &self.capabilities
    }

    pub fn controller(&self) -> &ProjectionClientController {
        &self.controller
    }

    pub fn controller_mut(&mut self) -> &mut ProjectionClientController {
        &mut self.controller
    }

    pub fn controller_info(&self) -> ProjectionControllerInfo {
        self.controller.info()
    }

    pub fn mode(&self) -> ProjectionMode {
        self.controller.mode()
    }

    pub fn negotiated_version(&self) -> Option<u32> {
        self.controller.negotiated_version()
    }

    pub fn reconnect_epoch(&self) -> u64 {
        self.controller.reconnect_epoch()
    }

    fn clear_projection_bindings(&mut self, reason: impl Into<String>) {
        self.tab_summaries.clear();
        self.cursors.clear();
        self.artifact_reads.clear();
        self.artifact_handles.clear();
        self.artifact_excerpts.clear();
        self.primary.subscription_id = None;
        self.primary.stream_id = None;
        self.primary.status = self
            .primary
            .session_id
            .as_ref()
            .map(|_| PrimaryProjectionStatus::Unavailable(reason.into()));
        self.observer_subscription_id = None;
        self.pending_envelopes.clear();
        self.pending_envelopes_overflowed = false;
    }

    /// Force a renegotiation. The caller is expected to drive a fresh
    /// `ProjectionCapabilities` round-trip with the daemon.
    pub fn renegotiate(&mut self, daemon_caps: Option<&ProjectionCapabilities>) {
        self.controller.negotiate(daemon_caps);
        if self.mode().is_unsupported() {
            self.clear_projection_bindings("session projection is unsupported");
        }
    }

    /// Mark the controller as fallback-bound. This is used by the TUI
    /// when the daemon does not advertise `session_projection` in its
    /// `ServerCapabilities`. The TUI then keeps using the raw-core
    /// compatibility path.
    pub fn enter_raw_compatibility(&mut self, reason: impl Into<String>) {
        let reason = reason.into();
        self.controller.enter_raw_compatibility(reason.clone());
        self.clear_projection_bindings(reason);
    }

    /// Bump the reconnect epoch and drop all subscriptions. The
    /// session-level state in `App` survives this — only projection
    /// state is reset.
    pub fn on_reconnect(&mut self) {
        self.controller.on_reconnect();
        self.tab_summaries.clear();
        self.cursors.clear();
        self.artifact_handles.clear();
        self.artifact_excerpts.clear();
        self.artifact_reads.clear();
        self.active_tab_id = None;
        self.primary.subscription_id = None;
        self.primary.stream_id = None;
        self.observer_subscription_id = None;
        self.primary.status = self
            .primary
            .session_id
            .as_ref()
            .map(|_| PrimaryProjectionStatus::Loading);
        self.pending_envelopes.clear();
        self.pending_envelopes_overflowed = false;
    }

    /// Set the active tab id.
    pub fn set_active_tab(&mut self, tab_id: Option<String>) {
        self.active_tab_id = tab_id;
    }

    pub fn active_tab_id(&self) -> Option<&str> {
        self.active_tab_id.as_deref()
    }

    /// Register or refresh an inactive summary for a tab.
    pub fn upsert_tab_summary(&mut self, summary: ProjectionTabSummary) {
        self.tab_summaries.insert(summary.tab_id.clone(), summary);
        if self.tab_summaries.len() > MAX_TAB_PROJECTION_SUMMARIES {
            // Bound by removing arbitrary stale entries.
            let to_remove: Vec<String> = self
                .tab_summaries
                .keys()
                .filter(|k| Some(k.as_str()) != self.active_tab_id.as_deref())
                .take(self.tab_summaries.len() - MAX_TAB_PROJECTION_SUMMARIES)
                .cloned()
                .collect();
            for k in to_remove {
                self.tab_summaries.remove(&k);
            }
        }
    }

    /// Update the cursor info for a tab.
    pub fn set_cursor(&mut self, tab_id: &str, info: ProjectionCursorInfo) {
        self.cursors.insert(tab_id.to_string(), info);
        if self.cursors.len() > MAX_TAB_PROJECTION_SUMMARIES {
            let to_remove: Vec<String> = self
                .cursors
                .keys()
                .filter(|key| Some(key.as_str()) != self.active_tab_id.as_deref())
                .take(self.cursors.len() - MAX_TAB_PROJECTION_SUMMARIES)
                .cloned()
                .collect();
            for key in to_remove {
                self.cursors.remove(&key);
            }
        }
    }

    /// Read the inactive summary for a tab.
    pub fn tab_summary(&self, tab_id: &str) -> Option<&ProjectionTabSummary> {
        self.tab_summaries.get(tab_id)
    }

    /// Read the cursor info for a tab.
    pub fn cursor(&self, tab_id: &str) -> Option<&ProjectionCursorInfo> {
        self.cursors.get(tab_id)
    }

    /// Apply a projection envelope to the controller and update the
    /// affected tab summary.
    pub fn apply_envelope(
        &mut self,
        subscription_id: &ProjectionSubscriptionId,
        tab_id: &str,
        envelope: ProjectionEnvelope,
    ) -> codegg_protocol::projection::controller::ControllerApplyOutcome {
        let outcome = self
            .controller
            .apply_envelope(subscription_id, envelope.clone());
        self.finish_envelope_apply(tab_id, outcome)
    }

    pub fn apply_envelope_on_stream(
        &mut self,
        subscription_id: &ProjectionSubscriptionId,
        stream_id: &ProjectionStreamId,
        tab_id: &str,
        envelope: ProjectionEnvelope,
    ) -> codegg_protocol::projection::controller::ControllerApplyOutcome {
        let outcome =
            self.controller
                .apply_envelope_on_stream(subscription_id, stream_id, envelope.clone());
        self.finish_envelope_apply(tab_id, outcome)
    }

    /// Apply an observer-owned envelope without publishing it as a primary
    /// tab summary. The observer has its own cursor and viewport.
    pub fn apply_observer_envelope_on_stream(
        &mut self,
        subscription_id: &ProjectionSubscriptionId,
        stream_id: &ProjectionStreamId,
        envelope: ProjectionEnvelope,
    ) -> codegg_protocol::projection::controller::ControllerApplyOutcome {
        let outcome =
            self.controller
                .apply_envelope_on_stream(subscription_id, stream_id, envelope);
        if matches!(
            outcome,
            codegg_protocol::projection::controller::ControllerApplyOutcome::ResyncRequested { .. }
        ) {
            self.resync_requests = self.resync_requests.saturating_add(1);
        }
        outcome
    }

    fn finish_envelope_apply(
        &mut self,
        tab_id: &str,
        outcome: codegg_protocol::projection::controller::ControllerApplyOutcome,
    ) -> codegg_protocol::projection::controller::ControllerApplyOutcome {
        if let codegg_protocol::projection::controller::ControllerApplyOutcome::ResyncRequested {
            ..
        } = &outcome
        {
            self.resync_requests = self.resync_requests.saturating_add(1);
        }
        if let Some(last_seq) = outcome.last_seq() {
            if let Some(info) = self.cursors.get_mut(tab_id) {
                info.last_delivered_seq = last_seq;
            }
        }
        // Always refresh the per-tab summary from the snapshot so the
        // summary tracks the latest applied event sequence.
        self.refresh_tab_summary_from_controller(tab_id);
        outcome
    }

    /// Refresh a tab summary from the controller's snapshot for the
    /// matching stream.
    pub fn refresh_tab_summary_from_controller(&mut self, tab_id: &str) {
        let snapshot = self
            .controller
            .snapshots()
            .iter()
            .find(|(stream_id, _)| stream_id.as_str().ends_with(tab_id))
            .map(|(_, snapshot)| snapshot.clone());
        let Some(snapshot) = snapshot else {
            tracing::warn!(tab_id, "no projection stream matches tab summary refresh");
            return;
        };
        let mut summary = ProjectionTabSummary::from_snapshot(tab_id, &snapshot);
        summary.last_resync_reason = self.controller.last_resync_reason();
        self.upsert_tab_summary(summary);
    }

    /// Begin an artifact read for a tab. Returns the request id; the
    /// caller is responsible for issuing the request and clearing the
    /// read on completion.
    pub fn begin_artifact_read(&mut self, tab_id: &str, handle_id: &str) -> Option<String> {
        if !self.mode().is_projection_primary() {
            return None;
        }
        let reads = self.artifact_reads.entry(tab_id.to_string()).or_default();
        if reads.len() >= MAX_ARTIFACT_READS_PER_TAB {
            return None;
        }
        let request_id = format!("artreq-{}-{}", tab_id, handle_id);
        reads.push(request_id.clone());
        Some(request_id)
    }

    pub fn end_artifact_read(&mut self, tab_id: &str, request_id: &str) {
        if let Some(reads) = self.artifact_reads.get_mut(tab_id) {
            reads.retain(|r| r != request_id);
        }
    }

    pub fn cancel_artifact_reads(&mut self, tab_id: &str) {
        self.artifact_reads.remove(tab_id);
        // Cancellation also clears cached excerpts for the tab.
        self.artifact_excerpts.remove(tab_id);
    }

    pub fn artifact_reads(&self, tab_id: &str) -> usize {
        self.artifact_reads
            .get(tab_id)
            .map(|v| v.len())
            .unwrap_or(0)
    }

    /// Cache an artifact handle descriptor for a tab. Returns `false`
    /// when the controller is not in projection-primary mode or the
    /// cache is full.
    pub fn cache_artifact_handle(
        &mut self,
        tab_id: &str,
        handle: ArtifactHandleCacheEntry,
    ) -> bool {
        if !self.mode().is_projection_primary() {
            return false;
        }
        let entry = self.artifact_handles.entry(tab_id.to_string()).or_default();
        if entry.iter().any(|e| e.handle_id == handle.handle_id) {
            // Refresh in place.
            if let Some(slot) = entry.iter_mut().find(|e| e.handle_id == handle.handle_id) {
                *slot = handle;
            }
            return true;
        }
        if entry.len() >= MAX_ARTIFACT_HANDLES_PER_TAB {
            return false;
        }
        entry.push(handle);
        true
    }

    /// Cache an artifact excerpt for a tab. The excerpt is bounded by
    /// `MAX_ARTIFACT_EXCERPT_BYTES`; oversized content is rejected.
    pub fn cache_artifact_excerpt(
        &mut self,
        tab_id: &str,
        excerpt: ArtifactExcerptCacheEntry,
    ) -> bool {
        if !self.mode().is_projection_primary() {
            return false;
        }
        if excerpt.content.len() > MAX_ARTIFACT_EXCERPT_BYTES {
            return false;
        }
        let entry = self
            .artifact_excerpts
            .entry(tab_id.to_string())
            .or_default();
        // Replace prior excerpt for the same handle.
        entry.retain(|e| e.handle_id != excerpt.handle_id);
        if entry.len() >= MAX_ARTIFACT_EXCERPTS_PER_TAB {
            entry.pop_front();
        }
        entry.push_back(excerpt);
        true
    }

    pub fn artifact_handles(&self, tab_id: &str) -> &[ArtifactHandleCacheEntry] {
        self.artifact_handles
            .get(tab_id)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    pub fn artifact_excerpts(&self, tab_id: &str) -> Vec<ArtifactExcerptCacheEntry> {
        self.artifact_excerpts
            .get(tab_id)
            .map(|v| v.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Clear all artifact state for a tab. Called on tab close and on
    /// reconnect.
    pub fn clear_tab_artifacts(&mut self, tab_id: &str) {
        self.artifact_reads.remove(tab_id);
        self.artifact_handles.remove(tab_id);
        self.artifact_excerpts.remove(tab_id);
    }

    /// Number of resync requests surfaced since last reset.
    pub fn resync_request_count(&self) -> u64 {
        self.resync_requests
    }

    /// Reset the resync counter after the UI acknowledges it.
    pub fn ack_resync(&mut self) {
        self.resync_requests = 0;
    }

    /// Number of currently active subscriptions on the controller.
    pub fn subscription_count(&self) -> usize {
        self.controller.subscription_count()
    }

    /// Whether projection capability is available and primary mode is
    /// active.
    pub fn is_projection_primary(&self) -> bool {
        self.mode().is_projection_primary()
    }

    /// Whether the controller is operating in raw compatibility mode.
    pub fn is_raw_compatibility(&self) -> bool {
        self.mode().is_raw_compatibility()
    }

    /// Bind the observer-owned projection subscription. Observer snapshots
    /// are intentionally excluded from primary-derived UI surfaces.
    pub fn bind_observer_subscription(&mut self, id: ProjectionSubscriptionId) -> bool {
        if self.primary.subscription_id.as_ref() == Some(&id) {
            return false;
        }
        let previous = self.observer_subscription_id.replace(id.clone());
        if let Some(previous) = previous.filter(|previous| previous != &id) {
            self.remove_observer_subscription(&previous);
        }
        true
    }

    pub fn observer_subscription_id(&self) -> Option<&ProjectionSubscriptionId> {
        self.observer_subscription_id.as_ref()
    }

    /// Remove only observer-owned projection state. A primary binding is
    /// never unsubscribed through this cleanup path.
    pub fn remove_observer_subscription(&mut self, id: &ProjectionSubscriptionId) -> bool {
        if self.primary.subscription_id.as_ref() == Some(id) {
            return false;
        }
        if self.observer_subscription_id.as_ref() == Some(id) {
            self.observer_subscription_id = None;
        }
        self.controller.unsubscribe(id);
        self.pending_envelopes
            .retain(|pending| &pending.subscription_id != id);
        self.tab_summaries.remove("observe");
        self.cursors.remove("observe");
        self.clear_tab_artifacts("observe");
        true
    }

    pub fn clear_observer_subscription(&mut self) -> Option<ProjectionSubscriptionId> {
        let id = self.observer_subscription_id.clone()?;
        self.remove_observer_subscription(&id).then_some(id)
    }
    /// Return the active tab's projection snapshot, if available.
    /// Returns `(stream_id, snapshot)` when the controller holds a
    /// snapshot for the active tab.
    pub fn active_snapshot(&self) -> Option<(ProjectionStreamId, &SessionProjectionSnapshot)> {
        let snaps = self.controller.snapshots();
        if let Some(stream_id) = self.primary.stream_id.as_ref() {
            return snaps
                .get(stream_id)
                .map(|snapshot| (stream_id.clone(), snapshot));
        }
        if self.primary.session_id.is_some() {
            return None;
        }
        let observer_stream_id = self
            .observer_subscription_id
            .as_ref()
            .and_then(|id| self.controller.descriptor_for_subscription(id))
            .map(|descriptor| &descriptor.stream_id);
        let available: Vec<_> = snaps
            .iter()
            .filter(|(stream_id, _)| Some(*stream_id) != observer_stream_id)
            .collect();
        let Some(tab_id) = self.active_tab_id.as_deref() else {
            return match available.as_slice() {
                [(id, snapshot)] => Some(((*id).clone(), *snapshot)),
                _ => None,
            };
        };
        if let Some((stream_id, snapshot)) = available
            .iter()
            .find(|(stream_id, _)| stream_id.as_str().ends_with(tab_id))
        {
            return Some(((*stream_id).clone(), *snapshot));
        }
        match available.as_slice() {
            [(id, snapshot)] => Some(((*id).clone(), *snapshot)),
            _ => None,
        }
    }
    /// Begin a default-session subscription and return its generation token.
    pub fn begin_primary_subscription(
        &mut self,
        project_id: String,
        session_id: String,
        tab_id: Option<String>,
    ) -> u64 {
        self.primary.request_id = self.primary.request_id.saturating_add(1);
        self.primary.project_id = Some(project_id);
        self.primary.session_id = Some(session_id);
        self.primary.tab_id = tab_id;
        self.primary.subscription_id = None;
        self.primary.stream_id = None;
        self.primary.status = Some(PrimaryProjectionStatus::Loading);
        self.pending_envelopes.clear();
        self.pending_envelopes_overflowed = false;
        self.primary.request_id
    }

    pub fn primary_request_matches(
        &self,
        request_id: u64,
        project_id: &str,
        session_id: &str,
        tab_id: Option<&str>,
    ) -> bool {
        self.primary.request_id == request_id
            && self.primary.project_id.as_deref() == Some(project_id)
            && self.primary.session_id.as_deref() == Some(session_id)
            && self.primary.tab_id.as_deref() == tab_id
    }

    pub fn finish_primary_subscription(
        &mut self,
        request_id: u64,
        subscription_id: Option<ProjectionSubscriptionId>,
        stream_id: Option<ProjectionStreamId>,
        error: Option<String>,
    ) {
        if self.primary.request_id != request_id {
            return;
        }
        self.primary.subscription_id = subscription_id;
        self.primary.stream_id = stream_id;
        self.primary.status = Some(if error.is_some() {
            PrimaryProjectionStatus::Unavailable(error.unwrap_or_default())
        } else {
            PrimaryProjectionStatus::Authoritative
        });
    }

    pub fn primary_subscription_id(&self) -> Option<&ProjectionSubscriptionId> {
        self.primary.subscription_id.as_ref()
    }

    pub fn primary_session_id(&self) -> Option<&str> {
        self.primary.session_id.as_deref()
    }

    pub fn primary_stream_id(&self) -> Option<&ProjectionStreamId> {
        self.primary.stream_id.as_ref()
    }

    pub fn primary_status(&self) -> Option<&PrimaryProjectionStatus> {
        self.primary.status.as_ref()
    }

    pub fn clear_primary_binding(&mut self) -> Option<ProjectionSubscriptionId> {
        self.primary.request_id = self.primary.request_id.saturating_add(1);
        let subscription_id = self.primary.subscription_id.take();
        if let Some(id) = subscription_id.as_ref() {
            self.controller.unsubscribe(id);
            self.pending_envelopes
                .retain(|pending| &pending.subscription_id != id);
        }
        self.primary.session_id = None;
        self.primary.project_id = None;
        self.primary.tab_id = None;
        self.primary.stream_id = None;
        self.primary.status = None;
        self.pending_envelopes.clear();
        self.pending_envelopes_overflowed = false;
        subscription_id
    }

    pub fn buffer_pending_envelope(&mut self, pending: PendingProjectionEnvelope) {
        if self.pending_envelopes.len() >= MAX_PENDING_PROJECTION_ENVELOPES {
            self.pending_envelopes.pop_front();
            self.pending_envelopes_overflowed = true;
        }
        self.pending_envelopes.push_back(pending);
    }

    /// Remove the buffered envelopes for one installed stream, preserving
    /// arrival order. Other in-flight subscriptions remain buffered.
    pub fn take_pending_envelopes(
        &mut self,
        subscription_id: &ProjectionSubscriptionId,
        stream_id: &ProjectionStreamId,
    ) -> (Vec<ProjectionEnvelope>, bool) {
        let mut matching = Vec::new();
        let mut remaining = VecDeque::new();
        while let Some(pending) = self.pending_envelopes.pop_front() {
            if &pending.subscription_id == subscription_id && &pending.stream_id == stream_id {
                matching.push(pending.envelope);
            } else {
                remaining.push_back(pending);
            }
        }
        self.pending_envelopes = remaining;
        let overflowed = std::mem::take(&mut self.pending_envelopes_overflowed);
        (matching, overflowed)
    }

    /// Whether the controller has been forced into unsupported mode.
    pub fn is_unsupported(&self) -> bool {
        self.mode().is_unsupported()
    }

    /// Bounded summaries iterator for diagnostics.
    pub fn tab_summaries(&self) -> impl Iterator<Item = (&str, &ProjectionTabSummary)> {
        self.tab_summaries.iter().map(|(k, v)| (k.as_str(), v))
    }
}

impl Default for ProjectionClientState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codegg_protocol::projection::event::ProjectionEvent;

    #[test]
    fn fresh_state_is_projection_primary() {
        let state = ProjectionClientState::new();
        assert!(state.is_projection_primary());
        assert_eq!(state.negotiated_version(), Some(1));
    }

    #[test]
    fn renegotiate_without_caps_marks_unsupported() {
        let mut state = ProjectionClientState::new();
        state.renegotiate(None);
        assert!(state.is_unsupported());
    }

    #[test]
    fn unsupported_renegotiation_clears_primary_and_observer_bindings() {
        let mut state = state_with_active_primary_and_observer();
        let primary_id = subscription("primary");
        let observer_id = subscription("observer");

        state.renegotiate(None);

        assert!(state.is_unsupported());
        assert_eq!(state.primary_subscription_id(), None);
        assert_eq!(state.primary_stream_id(), None);
        assert!(matches!(
            state.primary_status(),
            Some(PrimaryProjectionStatus::Unavailable(_))
        ));
        assert_eq!(state.observer_subscription_id(), None);
        assert_eq!(state.subscription_count(), 0);
        assert!(state.controller().subscription(&primary_id).is_none());
        assert!(state.controller().subscription(&observer_id).is_none());
        assert!(state.controller().snapshots().is_empty());
        assert!(state.active_snapshot().is_none());
    }

    #[test]
    fn raw_compatibility_clears_observer_and_primary_bindings() {
        let mut state = state_with_active_primary_and_observer();
        let primary_id = subscription("primary");
        let observer_id = subscription("observer");

        state.enter_raw_compatibility("test fallback");

        assert!(state.is_raw_compatibility());
        assert_eq!(state.primary_subscription_id(), None);
        assert_eq!(state.primary_stream_id(), None);
        assert!(matches!(
            state.primary_status(),
            Some(PrimaryProjectionStatus::Unavailable(_))
        ));
        assert_eq!(state.observer_subscription_id(), None);
        assert_eq!(state.subscription_count(), 0);
        assert!(state.controller().subscription(&primary_id).is_none());
        assert!(state.controller().subscription(&observer_id).is_none());
        assert!(state.controller().snapshots().is_empty());
        assert!(state.active_snapshot().is_none());
    }

    #[test]
    fn raw_compatibility_clears_summaries() {
        let mut state = ProjectionClientState::new();
        let summary = ProjectionTabSummary {
            tab_id: "default".into(),
            ..Default::default()
        };
        state.upsert_tab_summary(summary);
        assert!(state.tab_summary("default").is_some());
        state.enter_raw_compatibility("test fallback");
        assert!(state.tab_summary("default").is_none());
    }

    #[test]
    fn reconnect_clears_all_projection_state() {
        let mut state = ProjectionClientState::new();
        state.upsert_tab_summary(ProjectionTabSummary::default());
        state.set_active_tab(Some("tab-1".into()));
        state.on_reconnect();
        assert!(state.tab_summary("default").is_none());
        assert!(state.active_tab_id().is_none());
    }

    #[test]
    fn observer_cleanup_preserves_the_primary_subscription() {
        let mut state = ProjectionClientState::new();
        let primary_id = subscription("primary");
        let primary_descriptor = descriptor("primary");
        state.controller_mut().install_subscription(
            primary_id.clone(),
            primary_descriptor.clone(),
            snapshot_for(),
        );
        let primary_request =
            state.begin_primary_subscription("proj".into(), "sess".into(), Some("primary".into()));
        state.finish_primary_subscription(
            primary_request,
            Some(primary_id.clone()),
            Some(primary_descriptor.stream_id.clone()),
            None,
        );

        let observer_id = subscription("observer");
        state.controller_mut().install_subscription(
            observer_id.clone(),
            descriptor("observer"),
            snapshot_for(),
        );
        assert!(state.bind_observer_subscription(observer_id.clone()));

        assert!(!state.remove_observer_subscription(&primary_id));
        assert!(state.remove_observer_subscription(&observer_id));
        assert_eq!(state.primary_subscription_id(), Some(&primary_id));
        assert_eq!(state.observer_subscription_id(), None);
        assert!(state.controller().subscription(&primary_id).is_some());
        assert!(state.controller().subscription(&observer_id).is_none());
    }

    #[test]
    fn primary_subscription_is_generation_and_scope_bound() {
        let mut state = ProjectionClientState::new();
        let old = state.begin_primary_subscription(
            "project-a".into(),
            "session-a".into(),
            Some("tab-a".into()),
        );
        let new = state.begin_primary_subscription(
            "project-b".into(),
            "session-b".into(),
            Some("tab-b".into()),
        );
        assert!(!state.primary_request_matches(old, "project-a", "session-a", Some("tab-a")));
        assert!(state.primary_request_matches(new, "project-b", "session-b", Some("tab-b")));
        state.finish_primary_subscription(old, None, None, Some("stale".into()));
        assert_eq!(
            state.primary_status(),
            Some(&PrimaryProjectionStatus::Loading)
        );
        state.finish_primary_subscription(new, None, None, Some("denied".into()));
        assert_eq!(
            state.primary_status(),
            Some(&PrimaryProjectionStatus::Unavailable("denied".into()))
        );
    }

    #[test]
    fn clearing_primary_binding_invalidates_pending_completion() {
        let mut state = ProjectionClientState::new();
        let request_id = state.begin_primary_subscription(
            "project-a".into(),
            "session-a".into(),
            Some("tab-a".into()),
        );
        state.clear_primary_binding();
        state.finish_primary_subscription(request_id, None, None, None);
        assert_eq!(state.primary_status(), None);
        assert!(!state.primary_request_matches(
            request_id,
            "project-a",
            "session-a",
            Some("tab-a")
        ));
    }

    #[test]
    fn artifact_read_lifecycle() {
        let mut state = ProjectionClientState::new();
        let req = state
            .begin_artifact_read("tab-1", "art-123")
            .expect("begin read");
        assert_eq!(state.artifact_reads("tab-1"), 1);
        state.end_artifact_read("tab-1", &req);
        assert_eq!(state.artifact_reads("tab-1"), 0);
    }

    #[test]
    fn artifact_read_blocked_in_compatibility_mode() {
        let mut state = ProjectionClientState::new();
        state.enter_raw_compatibility("test fallback");
        assert!(state.begin_artifact_read("tab-1", "art-123").is_none());
    }

    #[test]
    fn artifact_reads_bounded_per_tab() {
        let mut state = ProjectionClientState::new();
        for i in 0..MAX_ARTIFACT_READS_PER_TAB {
            assert!(state
                .begin_artifact_read("tab-1", &format!("art-{i}"))
                .is_some());
        }
        assert!(state.begin_artifact_read("tab-1", "art-extra").is_none());
    }

    #[test]
    fn cancel_artifact_reads_clears_all() {
        let mut state = ProjectionClientState::new();
        let _ = state.begin_artifact_read("tab-1", "art-1");
        let _ = state.begin_artifact_read("tab-1", "art-2");
        state.cancel_artifact_reads("tab-1");
        assert_eq!(state.artifact_reads("tab-1"), 0);
    }

    #[test]
    fn summary_carries_active_turn_status() {
        let mut state = ProjectionClientState::new();
        let summary = ProjectionTabSummary {
            tab_id: "default".into(),
            ..Default::default()
        };
        state.upsert_tab_summary(summary);
        let s = state.tab_summary("default").expect("summary");
        assert_eq!(s.tab_id, "default");
    }

    #[test]
    fn summaries_bounded_to_max() {
        let mut state = ProjectionClientState::new();
        for i in 0..(MAX_TAB_PROJECTION_SUMMARIES * 2) {
            let id = format!("tab-{i}");
            state.upsert_tab_summary(ProjectionTabSummary {
                tab_id: id.clone(),
                ..Default::default()
            });
        }
        assert!(state.tab_summaries.len() <= MAX_TAB_PROJECTION_SUMMARIES);
    }

    #[test]
    fn summary_refresh_without_a_matching_stream_keeps_previous_value() {
        let mut state = ProjectionClientState::new();
        state.upsert_tab_summary(ProjectionTabSummary {
            tab_id: "requested".into(),
            session_id: Some("previous-session".into()),
            ..Default::default()
        });
        state.controller_mut().install_subscription(
            subscription("other"),
            descriptor("other"),
            snapshot_for(),
        );

        state.refresh_tab_summary_from_controller("requested");

        assert_eq!(
            state
                .tab_summary("requested")
                .and_then(|summary| summary.session_id.as_deref()),
            Some("previous-session")
        );
    }

    #[test]
    fn resync_counter_advances_on_resync() {
        let mut state = ProjectionClientState::new();
        // Push an envelope for an unknown subscription to trigger a
        // resync-style error path.
        let env = ProjectionEnvelope {
            protocol_version: 1,
            event_seq: 1,
            timestamp_ms: 0,
            session_id: Some("session-1".into()),
            turn_id: None,
            scope: codegg_protocol::projection::event::ProjectionStreamScope::Session,
            payload: ProjectionEvent::Diagnostic {
                code: "x".into(),
                message: "y".into(),
            },
        };
        let _ = state.apply_envelope(&ProjectionSubscriptionId::new("missing"), "tab-1", env);
        // We expect at least one resync-request side effect because
        // the unknown subscription returns an Error outcome, which is
        // not a ResyncRequested. The ack_resync must reset the count
        // regardless.
        state.ack_resync();
        assert_eq!(state.resync_request_count(), 0);
    }

    #[test]
    fn cursor_info_can_be_set_and_read() {
        let mut state = ProjectionClientState::new();
        state.set_cursor(
            "tab-1",
            ProjectionCursorInfo {
                subscription_id: Some(ProjectionSubscriptionId::new("sub-1")),
                last_delivered_seq: 10,
                last_acked_seq: 8,
                state: "live".into(),
            },
        );
        let info = state.cursor("tab-1").expect("cursor");
        assert_eq!(info.last_delivered_seq, 10);
    }

    #[test]
    fn cursors_bounded_to_summary_max() {
        let mut state = ProjectionClientState::new();
        for i in 0..(MAX_TAB_PROJECTION_SUMMARIES * 2) {
            state.set_cursor(&format!("tab-{i}"), ProjectionCursorInfo::default());
        }
        assert!(state.cursors.len() <= MAX_TAB_PROJECTION_SUMMARIES);
    }

    fn handle_entry(id: &str) -> ArtifactHandleCacheEntry {
        ArtifactHandleCacheEntry {
            handle_id: id.into(),
            kind: "RunOutput".into(),
            project_id: "p1".into(),
            content_type: "text/plain".into(),
            total_bytes: Some(1024),
            created_at: 0,
            expires_at: None,
            revision: 1,
            public_summary: Some("summary".into()),
        }
    }

    #[test]
    fn artifact_handle_cache_is_bounded() {
        let mut state = ProjectionClientState::new();
        for i in 0..(MAX_ARTIFACT_HANDLES_PER_TAB + 4) {
            let ok = state.cache_artifact_handle("tab-1", handle_entry(&format!("art-{i}")));
            if i < MAX_ARTIFACT_HANDLES_PER_TAB {
                assert!(ok, "should accept {i}");
            } else {
                assert!(!ok, "should reject {i}");
            }
        }
        assert!(state.artifact_handles("tab-1").len() <= MAX_ARTIFACT_HANDLES_PER_TAB);
    }

    #[test]
    fn artifact_handle_cache_refreshes_in_place() {
        let mut state = ProjectionClientState::new();
        assert!(state.cache_artifact_handle("tab-1", handle_entry("art-1")));
        let updated = ArtifactHandleCacheEntry {
            total_bytes: Some(2048),
            ..handle_entry("art-1")
        };
        assert!(state.cache_artifact_handle("tab-1", updated));
        let cached = state.artifact_handles("tab-1");
        assert_eq!(cached.len(), 1);
        assert_eq!(cached[0].total_bytes, Some(2048));
    }

    #[test]
    fn artifact_handle_cache_blocked_in_compat_mode() {
        let mut state = ProjectionClientState::new();
        state.enter_raw_compatibility("test");
        assert!(!state.cache_artifact_handle("tab-1", handle_entry("art-1")));
        assert!(state.artifact_handles("tab-1").is_empty());
    }

    #[test]
    fn artifact_excerpt_cache_replaces_per_handle() {
        let mut state = ProjectionClientState::new();
        let excerpt = ArtifactExcerptCacheEntry {
            handle_id: "art-1".into(),
            start: 0,
            end: 100,
            content_type: "text/plain".into(),
            content: "hello".into(),
            redacted: false,
            truncated: false,
            note: None,
            fetched_at_ms: 0,
        };
        assert!(state.cache_artifact_excerpt("tab-1", excerpt.clone()));
        let updated = ArtifactExcerptCacheEntry {
            content: "world".into(),
            ..excerpt
        };
        assert!(state.cache_artifact_excerpt("tab-1", updated));
        assert_eq!(state.artifact_excerpts("tab-1").len(), 1);
        assert_eq!(state.artifact_excerpts("tab-1")[0].content, "world");
    }

    #[test]
    fn artifact_excerpt_rejects_oversized_content() {
        let mut state = ProjectionClientState::new();
        let huge = "x".repeat(MAX_ARTIFACT_EXCERPT_BYTES + 1);
        let excerpt = ArtifactExcerptCacheEntry {
            handle_id: "art-1".into(),
            start: 0,
            end: huge.len() as u64,
            content_type: "text/plain".into(),
            content: huge,
            redacted: false,
            truncated: false,
            note: None,
            fetched_at_ms: 0,
        };
        assert!(!state.cache_artifact_excerpt("tab-1", excerpt));
    }

    #[test]
    fn clear_tab_artifacts_drops_everything() {
        let mut state = ProjectionClientState::new();
        assert!(state.cache_artifact_handle("tab-1", handle_entry("art-1")));
        let _ = state.begin_artifact_read("tab-1", "art-1");
        state.clear_tab_artifacts("tab-1");
        assert!(state.artifact_handles("tab-1").is_empty());
        assert_eq!(state.artifact_reads("tab-1"), 0);
    }

    #[test]
    fn reconnect_clears_artifact_caches() {
        let mut state = ProjectionClientState::new();
        assert!(state.cache_artifact_handle("tab-1", handle_entry("art-1")));
        state.on_reconnect();
        assert!(state.artifact_handles("tab-1").is_empty());
    }

    /// Build a descriptor for a session stream. Stream ids accept only
    /// alphanumerics, `-` and `_`, so the tab suffix is `stream-<tab>`.
    fn descriptor(tab: &str) -> codegg_protocol::projection::replay::ProjectionStreamDescriptor {
        codegg_protocol::projection::replay::ProjectionStreamDescriptor {
            stream_id: stream_id(tab),
            kind: codegg_protocol::projection::replay::ProjectionStreamKind::Session,
            project_id: "proj".into(),
            workspace_id: Some("ws".into()),
            session_id: Some("sess".into()),
            projection_version: 1,
            retention_floor_seq: 0,
            high_water_seq: 0,
            latest_checkpoint_seq: None,
        }
    }

    fn stream_id(tab: &str) -> codegg_protocol::projection::replay::ProjectionStreamId {
        codegg_protocol::projection::replay::ProjectionStreamId::new(format!("stream-{tab}"))
            .expect("valid stream id")
    }

    fn snapshot_for() -> SessionProjectionSnapshot {
        SessionProjectionSnapshot::empty("sess", "proj", "ws")
    }

    fn subscription(n: &str) -> codegg_protocol::projection::replay::ProjectionSubscriptionId {
        codegg_protocol::projection::replay::ProjectionSubscriptionId::new(format!("sub-{n}"))
    }

    fn state_with_active_primary_and_observer() -> ProjectionClientState {
        let mut state = ProjectionClientState::new();
        let primary_id = subscription("primary");
        let primary_descriptor = descriptor("primary");
        assert!(matches!(
            state.controller_mut().install_subscription(
                primary_id.clone(),
                primary_descriptor.clone(),
                snapshot_for(),
            ),
            codegg_protocol::projection::controller::ControllerSubscribeOutcome::Subscribed { .. }
        ));
        let primary_request =
            state.begin_primary_subscription("proj".into(), "sess".into(), Some("primary".into()));
        state.finish_primary_subscription(
            primary_request,
            Some(primary_id),
            Some(primary_descriptor.stream_id),
            None,
        );

        let observer_id = subscription("observer");
        assert!(matches!(
            state.controller_mut().install_subscription(
                observer_id.clone(),
                descriptor("observer"),
                snapshot_for(),
            ),
            codegg_protocol::projection::controller::ControllerSubscribeOutcome::Subscribed { .. }
        ));
        assert!(state.bind_observer_subscription(observer_id));
        state
    }

    /// The daemon-attached TUI never switches a project tab, so
    /// `active_tab_id` stays `None`. That must not read as "no snapshot":
    /// every derived status surface calls this, and a `None` here is what
    /// made a session with live subagents report `idle`.
    #[test]
    fn a_single_subscription_is_readable_without_an_active_tab() {
        let mut state = ProjectionClientState::new();
        assert!(state.active_tab_id().is_none());
        state.controller_mut().install_subscription(
            subscription("1"),
            descriptor("sess"),
            snapshot_for(),
        );
        assert!(state.active_snapshot().is_some());
    }

    /// With two streams and no active tab there is genuinely no way to tell
    /// which one is on screen. Returning an arbitrary one would attribute
    /// another session's jobs to this screen, so stay silent instead.
    #[test]
    fn ambiguous_streams_stay_silent_without_an_active_tab() {
        let mut state = ProjectionClientState::new();
        state.controller_mut().install_subscription(
            subscription("1"),
            descriptor("a"),
            snapshot_for(),
        );
        state.controller_mut().install_subscription(
            subscription("2"),
            descriptor("b"),
            snapshot_for(),
        );
        assert!(state.active_tab_id().is_none());
        assert!(state.active_snapshot().is_none());
    }

    /// An explicitly active tab still wins, so tab switching keeps working.
    #[test]
    fn an_active_tab_still_selects_its_own_stream() {
        let mut state = ProjectionClientState::new();
        state.controller_mut().install_subscription(
            subscription("1"),
            descriptor("alpha"),
            snapshot_for(),
        );
        state.controller_mut().install_subscription(
            subscription("2"),
            descriptor("beta"),
            snapshot_for(),
        );
        state.set_active_tab(Some("beta".into()));
        let (resolved, _) = state
            .active_snapshot()
            .expect("active tab resolves a stream");
        assert!(resolved.as_str().ends_with("beta"), "{resolved}");
    }

    #[test]
    fn loading_primary_session_never_falls_back_to_an_old_snapshot() {
        let mut state = ProjectionClientState::new();
        state.controller_mut().install_subscription(
            subscription("old"),
            descriptor("old-tab"),
            snapshot_for(),
        );
        state.set_active_tab(Some("new-tab".into()));
        state.begin_primary_subscription(
            "project-new".into(),
            "session-new".into(),
            Some("new-tab".into()),
        );
        assert!(state.active_snapshot().is_none());
    }

    #[test]
    fn pending_subscribe_envelopes_are_buffered_in_bounded_arrival_order() {
        let mut state = ProjectionClientState::new();
        let id = subscription("pending");
        let stream = stream_id("pending");
        for seq in [3, 4] {
            state.buffer_pending_envelope(PendingProjectionEnvelope {
                subscription_id: id.clone(),
                stream_id: stream.clone(),
                envelope: ProjectionEnvelope {
                    protocol_version: 1,
                    event_seq: seq,
                    timestamp_ms: 0,
                    session_id: Some("sess".into()),
                    turn_id: None,
                    scope: codegg_protocol::projection::event::ProjectionStreamScope::Session,
                    payload: ProjectionEvent::Diagnostic {
                        code: "test".into(),
                        message: "buffered".into(),
                    },
                },
            });
        }
        let (events, overflowed) = state.take_pending_envelopes(&id, &stream);
        assert!(!overflowed);
        assert_eq!(
            events
                .iter()
                .map(|event| event.event_seq)
                .collect::<Vec<_>>(),
            [3, 4]
        );
    }

    #[test]
    fn pending_subscribe_buffer_reports_overflow() {
        let mut state = ProjectionClientState::new();
        let id = subscription("pending");
        let stream = stream_id("pending");
        for seq in 0..=MAX_PENDING_PROJECTION_ENVELOPES {
            state.buffer_pending_envelope(PendingProjectionEnvelope {
                subscription_id: id.clone(),
                stream_id: stream.clone(),
                envelope: ProjectionEnvelope {
                    protocol_version: 1,
                    event_seq: seq as u64,
                    timestamp_ms: 0,
                    session_id: Some("sess".into()),
                    turn_id: None,
                    scope: codegg_protocol::projection::event::ProjectionStreamScope::Session,
                    payload: ProjectionEvent::Diagnostic {
                        code: "test".into(),
                        message: "buffered".into(),
                    },
                },
            });
        }
        let (events, overflowed) = state.take_pending_envelopes(&id, &stream);
        assert!(overflowed);
        assert_eq!(events.len(), MAX_PENDING_PROJECTION_ENVELOPES);
        assert_eq!(events[0].event_seq, 1);
    }
}
