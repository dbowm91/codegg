//! Cached remote SSH host list and request fences for the `/ssh` box.
//!
//! The daemon owns durable hosts, live connection status, credentials and
//! retry/backoff; this state holds the last accepted summary list plus
//! generation-fenced request slots. It performs no filesystem, process or
//! credential access and never stores a password.

use codegg::protocol::dto::RemoteHostSummaryDto;

use crate::app::state::AsyncUiRequestState;

/// One async mutation slot on the `/ssh` box. Each slot carries its own
/// request generation so a slow add cannot be completed by — or overwrite —
/// a delete or connect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SshMutationSlot {
    Add,
    Delete,
    Connect,
}

/// Cached remote-host summaries and their request fences.
#[derive(Debug, Clone)]
pub struct SshState {
    hosts: Vec<RemoteHostSummaryDto>,
    revision: u64,
    generation: u64,
    list_loading: bool,
    list_error: Option<String>,
    add_request: AsyncUiRequestState,
    delete_request: AsyncUiRequestState,
    connect_request: AsyncUiRequestState,
}

impl Default for SshState {
    fn default() -> Self {
        Self {
            hosts: Vec::new(),
            revision: 0,
            generation: 0,
            list_loading: false,
            list_error: None,
            add_request: AsyncUiRequestState::new(),
            delete_request: AsyncUiRequestState::new(),
            connect_request: AsyncUiRequestState::new(),
        }
    }
}

impl SshState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn hosts(&self) -> &[RemoteHostSummaryDto] {
        &self.hosts
    }

    pub fn list_loading(&self) -> bool {
        self.list_loading
    }

    pub fn list_error(&self) -> Option<&str> {
        self.list_error.as_deref()
    }

    /// Clear the cached list and in-flight fences. Used when the connection
    /// resets so a restarted daemon's generation starts over.
    pub fn reset(&mut self) {
        self.hosts.clear();
        self.generation = self.generation.wrapping_add(1);
        self.list_loading = false;
        self.list_error = None;
        self.revision = self.revision.wrapping_add(1);
        self.add_request = AsyncUiRequestState::new();
        self.delete_request = AsyncUiRequestState::new();
        self.connect_request = AsyncUiRequestState::new();
    }

    // ── Host list fence ─────────────────────────────────────────────────

    /// Reserve the next list generation, or `None` while a list is in flight.
    pub fn begin_list_request(&mut self) -> Option<u64> {
        if self.list_loading {
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        self.list_loading = true;
        self.revision = self.revision.wrapping_add(1);
        Some(self.generation)
    }

    pub fn fail_list_request(&mut self, generation: u64, error: String) {
        if self.generation == generation && self.list_loading {
            self.list_loading = false;
            self.list_error = Some(error);
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Apply one list completion. Returns true when it belonged to the
    /// in-flight request; a stale generation is dropped. An error keeps the
    /// previous list so a transient failure never blanks the dialog.
    pub fn apply_hosts(
        &mut self,
        generation: u64,
        hosts: Option<Vec<RemoteHostSummaryDto>>,
        error: Option<String>,
    ) -> bool {
        if self.generation != generation || !self.list_loading {
            return false;
        }
        self.list_loading = false;
        match hosts {
            Some(hosts) => {
                self.hosts = hosts;
                self.list_error = None;
            }
            None => {
                self.list_error =
                    Some(error.unwrap_or_else(|| "could not list SSH hosts".to_string()));
            }
        }
        self.revision = self.revision.wrapping_add(1);
        true
    }

    // ── Event and mutation folds ────────────────────────────────────────

    /// Fold an added or revived host summary into the list, replacing the
    /// row with the same host id and keeping daemon order for new rows.
    pub fn upsert_host(&mut self, host: RemoteHostSummaryDto) {
        if let Some(existing) = self
            .hosts
            .iter_mut()
            .find(|existing| existing.host_id == host.host_id)
        {
            *existing = host;
        } else {
            self.hosts.push(host);
        }
        self.revision = self.revision.wrapping_add(1);
    }

    /// Remove one host row (deleted locally, or removed by a daemon event).
    pub fn remove_host(&mut self, host_id: &str) -> bool {
        let before = self.hosts.len();
        self.hosts.retain(|host| host.host_id != host_id);
        if self.hosts.len() == before {
            return false;
        }
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// Fold a live `RemoteHostStatusChanged` event onto one row. The
    /// fingerprints travel only with the failure that produced them; a
    /// connected or disconnected status clears them.
    pub fn apply_status_changed(
        &mut self,
        host_id: &str,
        status: &str,
        status_detail: Option<&str>,
        unauthenticated_fingerprints: Vec<String>,
    ) -> bool {
        let Some(host) = self.hosts.iter_mut().find(|host| host.host_id == host_id) else {
            return false;
        };
        let detail = status_detail.map(str::to_string);
        if host.status == status
            && host.status_detail == detail
            && host.unauthenticated_fingerprints == unauthenticated_fingerprints
        {
            return false;
        }
        host.status = status.to_string();
        host.status_detail = detail;
        host.unauthenticated_fingerprints = unauthenticated_fingerprints;
        self.revision = self.revision.wrapping_add(1);
        true
    }

    // ── Mutation slots ──────────────────────────────────────────────────

    fn slot(&self, slot: SshMutationSlot) -> &AsyncUiRequestState {
        match slot {
            SshMutationSlot::Add => &self.add_request,
            SshMutationSlot::Delete => &self.delete_request,
            SshMutationSlot::Connect => &self.connect_request,
        }
    }

    fn slot_mut(&mut self, slot: SshMutationSlot) -> &mut AsyncUiRequestState {
        match slot {
            SshMutationSlot::Add => &mut self.add_request,
            SshMutationSlot::Delete => &mut self.delete_request,
            SshMutationSlot::Connect => &mut self.connect_request,
        }
    }

    pub fn slot_loading(&self, slot: SshMutationSlot) -> bool {
        self.slot(slot).is_loading()
    }

    pub fn slot_error(&self, slot: SshMutationSlot) -> Option<&str> {
        self.slot(slot).last_error()
    }

    /// Reserve the next request id for `slot`, or `None` while busy.
    pub fn begin_slot(&mut self, slot: SshMutationSlot) -> Option<u64> {
        if self.slot(slot).is_loading() {
            return None;
        }
        let request_id = self.slot_mut(slot).begin();
        self.revision = self.revision.wrapping_add(1);
        Some(request_id)
    }

    pub fn finish_slot(&mut self, slot: SshMutationSlot, request_id: u64) -> bool {
        if !self.slot(slot).is_loading() {
            return false;
        }
        let finished = self.slot_mut(slot).finish(request_id);
        if finished {
            self.revision = self.revision.wrapping_add(1);
        }
        finished
    }

    pub fn fail_slot(&mut self, slot: SshMutationSlot, request_id: u64, error: String) -> bool {
        if !self.slot(slot).is_loading() {
            return false;
        }
        let failed = self.slot_mut(slot).fail(request_id, error);
        if failed {
            self.revision = self.revision.wrapping_add(1);
        }
        failed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(id: &str, name: &str, status: &str) -> RemoteHostSummaryDto {
        RemoteHostSummaryDto {
            host_id: id.to_string(),
            display_name: name.to_string(),
            host: format!("{name}.example.com"),
            port: 22,
            user: Some("deploy".into()),
            config_source: "codegg".into(),
            identity_kind: Some("file".into()),
            identity_path: Some("/keys/build".into()),
            node_binary: None,
            has_password: false,
            status: status.to_string(),
            status_detail: None,
            unauthenticated_fingerprints: Vec::new(),
        }
    }

    #[test]
    fn list_request_fence_drops_stale_replies_and_keeps_rows_on_error() {
        let mut state = SshState::new();
        let first = state.begin_list_request().expect("first list");
        assert!(
            state.begin_list_request().is_none(),
            "coalesces while loading"
        );
        assert!(state.apply_hosts(first, Some(vec![host("rh_1", "box", "connected")]), None));
        assert_eq!(state.hosts().len(), 1);

        let second = state.begin_list_request().expect("second list");
        assert!(!state.apply_hosts(first + 99, Some(vec![]), None));
        assert!(state.apply_hosts(second, None, Some("offline".into())));
        assert_eq!(state.list_error(), Some("offline"));
        assert_eq!(state.hosts().len(), 1, "an error keeps the previous list");
        assert!(!state.apply_hosts(second, Some(vec![]), None));
    }

    #[test]
    fn upsert_remove_and_reset_keep_rows_coherent() {
        let mut state = SshState::new();
        let list = state.begin_list_request().unwrap();
        state.apply_hosts(list, Some(vec![host("rh_1", "box", "disconnected")]), None);
        state.upsert_host(host("rh_1", "box", "connected"));
        assert_eq!(state.hosts().len(), 1);
        assert_eq!(state.hosts()[0].status, "connected");
        state.upsert_host(host("rh_2", "second", "error"));
        assert_eq!(state.hosts().len(), 2);
        assert!(state.remove_host("rh_1"));
        assert!(!state.remove_host("rh_1"));
        assert_eq!(state.hosts().len(), 1);
        let revision = state.revision();
        state.reset();
        assert!(state.hosts().is_empty());
        assert!(state.revision() > revision);
    }

    #[test]
    fn status_events_carry_and_clear_fingerprints() {
        let mut state = SshState::new();
        let list = state.begin_list_request().unwrap();
        state.apply_hosts(list, Some(vec![host("rh_1", "box", "disconnected")]), None);
        assert!(state.apply_status_changed(
            "rh_1",
            "error",
            Some("unknown_host_key"),
            vec!["SHA256:public-fingerprint".into()]
        ));
        assert_eq!(
            state.hosts()[0].status_detail.as_deref(),
            Some("unknown_host_key")
        );
        assert_eq!(
            state.hosts()[0].unauthenticated_fingerprints,
            vec!["SHA256:public-fingerprint".to_string()]
        );
        assert!(!state.apply_status_changed(
            "rh_1",
            "error",
            Some("unknown_host_key"),
            vec!["SHA256:public-fingerprint".into()]
        ));
        assert!(state.apply_status_changed("rh_1", "connected", None, Vec::new()));
        assert!(state.hosts()[0].unauthenticated_fingerprints.is_empty());
        assert!(!state.apply_status_changed("missing", "connected", None, Vec::new()));
    }

    #[test]
    fn mutation_slots_are_per_verb_and_fence_stale_completions() {
        let mut state = SshState::new();
        let add = state.begin_slot(SshMutationSlot::Add).expect("add starts");
        assert!(
            state.begin_slot(SshMutationSlot::Add).is_none(),
            "duplicate submit refused"
        );
        let delete = state
            .begin_slot(SshMutationSlot::Delete)
            .expect("a delete is independent of an add");
        assert!(state.finish_slot(SshMutationSlot::Add, add));
        assert!(!state.finish_slot(SshMutationSlot::Add, add));
        assert!(state.fail_slot(SshMutationSlot::Delete, delete, "boom".into()));
        assert_eq!(state.slot_error(SshMutationSlot::Delete), Some("boom"));
        assert!(!state.slot_loading(SshMutationSlot::Add));
        assert!(!state.slot_loading(SshMutationSlot::Delete));
    }
}
