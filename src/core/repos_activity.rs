//! Live, non-persisted session activity for the repositories panel.
//!
//! ADR-0103 D6: the daemon records the latest turn outcome and whether a
//! subagent task finished during the current active turn. This is memory-only
//! runtime state; a daemon restart resets every session to open/grey.
//!
//! The registry observes the same event stream clients see, installed on the
//! daemon's event log, so activity can never disagree with the events that
//! drove it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use codegg_protocol::core::CoreEvent;
use codegg_protocol::dto::{SessionActivityDto, SessionActivityStateDto};
use parking_lot::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Completed,
    Error,
}

#[derive(Debug, Clone, Copy, Default)]
struct Entry {
    active_turn: bool,
    outcome: Option<Outcome>,
    subagent_completed_in_turn: bool,
}

/// Memory-only per-session activity registry.
#[derive(Default)]
pub struct ReposActivityRegistry {
    entries: Mutex<HashMap<String, Entry>>,
    revision: AtomicU64,
}

impl ReposActivityRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Observe one published core event and update its session's activity.
    ///
    /// Returns true when the event changed activity state, so callers can
    /// decide whether clients need a refresh.
    pub fn observe(&self, event: &CoreEvent) -> bool {
        let mut entries = self.entries.lock();
        let changed = match event {
            CoreEvent::TurnStarted { session_id, .. } => {
                let entry = entries.entry(session_id.clone()).or_default();
                entry.active_turn = true;
                entry.outcome = None;
                entry.subagent_completed_in_turn = false;
                true
            }
            CoreEvent::TurnCompleted { session_id, .. } => {
                let entry = entries.entry(session_id.clone()).or_default();
                entry.active_turn = false;
                entry.outcome = Some(Outcome::Completed);
                entry.subagent_completed_in_turn = false;
                true
            }
            CoreEvent::TurnFailed { session_id, .. } => {
                let entry = entries.entry(session_id.clone()).or_default();
                entry.active_turn = false;
                entry.outcome = Some(Outcome::Error);
                entry.subagent_completed_in_turn = false;
                true
            }
            CoreEvent::SubagentCompleted { session_id, .. }
            | CoreEvent::SubagentFailed { session_id, .. } => {
                let entry = entries.entry(session_id.clone()).or_default();
                if entry.active_turn && !entry.subagent_completed_in_turn {
                    entry.subagent_completed_in_turn = true;
                    true
                } else {
                    false
                }
            }
            _ => false,
        };
        if changed {
            self.revision.fetch_add(1, Ordering::Relaxed);
        }
        changed
    }

    /// Snapshot one session's activity with the given live subagent count.
    pub fn snapshot(&self, session_id: &str, active_subagents: u32) -> SessionActivityDto {
        let entries = self.entries.lock();
        let entry = entries.get(session_id).copied().unwrap_or_default();
        let state = if entry.active_turn {
            if entry.subagent_completed_in_turn {
                SessionActivityStateDto::Partial
            } else {
                SessionActivityStateDto::Open
            }
        } else {
            match entry.outcome {
                Some(Outcome::Completed) => SessionActivityStateDto::Completed,
                Some(Outcome::Error) => SessionActivityStateDto::Error,
                None => SessionActivityStateDto::Open,
            }
        };
        SessionActivityDto {
            state,
            active_turn: entry.active_turn,
            active_subagents,
        }
    }

    /// Monotonic revision incremented by every activity transition.
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Relaxed)
    }

    /// Remove state for a session deleted from the panel runtime.
    pub fn forget(&self, session_id: &str) {
        if self.entries.lock().remove(session_id).is_some() {
            self.revision.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codegg_protocol::core::CoreEvent;

    fn turn_started(session: &str) -> CoreEvent {
        CoreEvent::TurnStarted {
            session_id: session.into(),
            turn_id: "turn-1".into(),
        }
    }

    fn turn_completed(session: &str) -> CoreEvent {
        CoreEvent::TurnCompleted {
            session_id: session.into(),
            turn_id: "turn-1".into(),
            stop_reason: "completed".into(),
            input_tokens: None,
            output_tokens: None,
            cached_tokens: None,
            reasoning_tokens: None,
            provider_allowance_micros: None,
            context_limit: None,
        }
    }

    fn turn_failed(session: &str) -> CoreEvent {
        CoreEvent::TurnFailed {
            session_id: session.into(),
            turn_id: Some("turn-1".into()),
            message: "failed".into(),
            category: None,
            usage: None,
        }
    }

    fn subagent_completed(session: &str) -> CoreEvent {
        CoreEvent::SubagentCompleted {
            session_id: session.into(),
            child_instance_id: "child-1".into(),
            task_id: 1,
            agent: "worker".into(),
            result_summary: "done".into(),
        }
    }

    #[test]
    fn restart_state_is_open_grey() {
        let registry = ReposActivityRegistry::new();
        let snapshot = registry.snapshot("s-1", 0);
        assert_eq!(snapshot.state, SessionActivityStateDto::Open);
        assert!(!snapshot.active_turn);
    }

    #[test]
    fn turn_start_clears_previous_outcome_and_sets_active() {
        let registry = ReposActivityRegistry::new();
        registry.observe(&turn_started("s"));
        registry.observe(&turn_completed("s"));
        assert_eq!(
            registry.snapshot("s", 0).state,
            SessionActivityStateDto::Completed
        );
        registry.observe(&turn_started("s"));
        let snapshot = registry.snapshot("s", 0);
        assert_eq!(snapshot.state, SessionActivityStateDto::Open);
        assert!(snapshot.active_turn);
    }

    #[test]
    fn success_is_green_and_failure_is_red() {
        let registry = ReposActivityRegistry::new();
        registry.observe(&turn_started("ok"));
        registry.observe(&turn_completed("ok"));
        registry.observe(&turn_started("bad"));
        registry.observe(&turn_failed("bad"));
        assert_eq!(
            registry.snapshot("ok", 0).state,
            SessionActivityStateDto::Completed
        );
        assert_eq!(
            registry.snapshot("bad", 0).state,
            SessionActivityStateDto::Error
        );
    }

    #[test]
    fn subagent_completion_during_active_turn_is_partial_blue() {
        let registry = ReposActivityRegistry::new();
        registry.observe(&turn_started("s"));
        assert!(registry.observe(&subagent_completed("s")));
        assert_eq!(
            registry.snapshot("s", 0).state,
            SessionActivityStateDto::Partial
        );
        // A subagent completing outside an active turn leaves no partial state.
        registry.observe(&turn_completed("s"));
        registry.observe(&subagent_completed("s"));
        assert_eq!(
            registry.snapshot("s", 0).state,
            SessionActivityStateDto::Completed
        );
    }

    #[test]
    fn active_turn_without_subagents_is_open_with_spinner() {
        let registry = ReposActivityRegistry::new();
        registry.observe(&turn_started("s"));
        let snapshot = registry.snapshot("s", 2);
        assert_eq!(snapshot.state, SessionActivityStateDto::Open);
        assert!(snapshot.active_turn);
        assert_eq!(snapshot.active_subagents, 2);
    }
}
