//! Shared policy-neutral state and lease primitives for durable notification queues.
//!
//! The generic job terminal notice queue
//! (`src/scheduler/job_notifications.rs`) and the background Tool Program
//! notification queue (`src/scheduler/tool_program_notifications.rs`) keep
//! distinct records, stores, tables, SQL CAS predicates, delivery content, and
//! lifecycle authority. They share only the six persisted state tokens, the
//! default queue bounds, and the pure lease/timestamp arithmetic applied by a
//! compare-and-set transition. This module owns no database handle, no
//! notification content, and no delivery policy.

use serde::{Deserialize, Serialize};

/// Default queue bounds shared by the durable notification services.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotificationQueueBounds {
    /// Maximum pending notices per session before the oldest is suppressed.
    pub max_pending_per_session: usize,
    /// Maximum age in milliseconds for a claimed notice before expiry.
    pub claim_lease_ms: i64,
    /// Maximum bytes for a single notice payload.
    pub max_payload_bytes: usize,
}

impl Default for NotificationQueueBounds {
    fn default() -> Self {
        Self {
            max_pending_per_session: 16,
            claim_lease_ms: 300_000,
            max_payload_bytes: 8_192,
        }
    }
}

/// The six durable notification queue states.
///
/// Serialized names are lowercase snake_case tokens and are also the SQLite
/// `state` column values; they remain byte-compatible with existing rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationQueueState {
    /// Terminal event recorded and awaiting claim.
    Pending,
    /// Claimed by a consumer with an active lease.
    Claimed,
    /// Claimed and acknowledged as consumed.
    Delivered,
    /// Suppressed by queue bounds or explicit suppression.
    Suppressed,
    /// Claim lease elapsed without acknowledgement.
    Expired,
    /// Terminal delivery failure.
    Failed,
}

/// Policy-neutral field changes applied by one notification state transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotificationLeaseTransition {
    /// Whether the transition enters the claimed state and records a lease.
    pub sets_claim: bool,
    /// Whether the transition clears the claim owner and lease deadline.
    pub clears_claim: bool,
    /// New `claim_lease_until` value for a claim transition, `None` otherwise.
    pub claim_lease_until: Option<i64>,
    /// New `delivered_at` value for a delivery transition, `None` otherwise.
    pub delivered_at: Option<i64>,
    /// Whether the transition increments the delivery retry counter.
    pub increments_retry: bool,
}

impl NotificationQueueState {
    /// Every state in declaration order.
    pub const ALL: [Self; 6] = [
        Self::Pending,
        Self::Claimed,
        Self::Delivered,
        Self::Suppressed,
        Self::Expired,
        Self::Failed,
    ];

    /// Stable persisted token for the state.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Claimed => "claimed",
            Self::Delivered => "delivered",
            Self::Suppressed => "suppressed",
            Self::Expired => "expired",
            Self::Failed => "failed",
        }
    }

    /// Parse a persisted state token; unknown or JSON-quoted values return `None`.
    pub fn from_token(token: &str) -> Option<Self> {
        match token {
            "pending" => Some(Self::Pending),
            "claimed" => Some(Self::Claimed),
            "delivered" => Some(Self::Delivered),
            "suppressed" => Some(Self::Suppressed),
            "expired" => Some(Self::Expired),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }

    /// Whether the state is terminal and never claimable again.
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Delivered | Self::Suppressed | Self::Expired | Self::Failed
        )
    }

    /// Lease deadline recorded when entering this state, saturating at `i64::MAX`.
    pub fn claim_lease_until(self, now: i64, claim_lease_ms: i64) -> Option<i64> {
        (self == Self::Claimed).then(|| now.saturating_add(claim_lease_ms))
    }

    /// Delivery timestamp recorded when entering this state.
    pub fn delivered_at(self, now: i64) -> Option<i64> {
        (self == Self::Delivered).then_some(now)
    }

    /// Pure lease/timestamp effects of transitioning *to* this state at `now`.
    pub fn lease_transition(self, now: i64, claim_lease_ms: i64) -> NotificationLeaseTransition {
        NotificationLeaseTransition {
            sets_claim: self == Self::Claimed,
            clears_claim: matches!(self, Self::Delivered | Self::Pending | Self::Expired),
            claim_lease_until: self.claim_lease_until(now, claim_lease_ms),
            delivered_at: self.delivered_at(now),
            increments_retry: self == Self::Claimed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_bounds_match_service_defaults() {
        let bounds = NotificationQueueBounds::default();
        assert_eq!(bounds.max_pending_per_session, 16);
        assert_eq!(bounds.claim_lease_ms, 300_000);
        assert_eq!(bounds.max_payload_bytes, 8_192);
    }

    #[test]
    fn state_tokens_round_trip_and_match_persisted_serde_names() {
        for state in NotificationQueueState::ALL {
            let token = state.as_str();
            assert_eq!(NotificationQueueState::from_token(token), Some(state));
            assert_eq!(
                serde_json::to_string(&state).expect("serialize state"),
                format!("\"{token}\"")
            );
            assert_eq!(
                state.is_terminal(),
                matches!(
                    state,
                    NotificationQueueState::Delivered
                        | NotificationQueueState::Suppressed
                        | NotificationQueueState::Expired
                        | NotificationQueueState::Failed
                )
            );
        }
        assert_eq!(NotificationQueueState::from_token("Pending"), None);
        assert_eq!(NotificationQueueState::from_token("\"pending\""), None);
        assert_eq!(NotificationQueueState::from_token("unknown"), None);
    }

    #[test]
    fn lease_transition_matches_service_transition_rules() {
        let now = 1_000i64;
        let lease_ms = 300_000i64;
        let pending = NotificationQueueState::Pending.lease_transition(now, lease_ms);
        assert!(!pending.sets_claim && pending.clears_claim);
        assert_eq!(pending.claim_lease_until, None);
        assert_eq!(pending.delivered_at, None);
        assert!(!pending.increments_retry);

        let claimed = NotificationQueueState::Claimed.lease_transition(now, lease_ms);
        assert!(claimed.sets_claim && !claimed.clears_claim);
        assert_eq!(claimed.claim_lease_until, Some(301_000));
        assert_eq!(claimed.delivered_at, None);
        assert!(claimed.increments_retry);

        let delivered = NotificationQueueState::Delivered.lease_transition(now, lease_ms);
        assert!(!delivered.sets_claim && delivered.clears_claim);
        assert_eq!(delivered.claim_lease_until, None);
        assert_eq!(delivered.delivered_at, Some(now));
        assert!(!delivered.increments_retry);

        for state in [
            NotificationQueueState::Suppressed,
            NotificationQueueState::Failed,
        ] {
            let transition = state.lease_transition(now, lease_ms);
            assert!(!transition.sets_claim && !transition.clears_claim);
            assert_eq!(transition.claim_lease_until, None);
            assert_eq!(transition.delivered_at, None);
            assert!(!transition.increments_retry);
        }

        let expired = NotificationQueueState::Expired.lease_transition(now, lease_ms);
        assert!(!expired.sets_claim && expired.clears_claim);
        assert_eq!(expired.claim_lease_until, None);
        assert_eq!(expired.delivered_at, None);
        assert!(!expired.increments_retry);

        assert_eq!(
            NotificationQueueState::Claimed
                .lease_transition(i64::MAX, 5)
                .claim_lease_until,
            Some(i64::MAX)
        );
        assert_eq!(
            NotificationQueueState::Claimed
                .lease_transition(100, -50)
                .claim_lease_until,
            Some(50)
        );
    }
}
