//! Daemon-owned retention for per-session scratch trees.
//!
//! Eligibility comes from durable session state, not tree contents. Accepted
//! turn receipts, non-terminal runs, and non-terminal jobs lease a tree. Each
//! candidate is rechecked and reclaimed under one immediate writer transaction;
//! pass bounds and retry limits keep the sweep finite.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use codegg_core::agent_run::{AgentRunStore, AgentRunStoreError};
use codegg_core::jobs::{JobState, JobStore, JobStoreError, JobStoreQuery};
use codegg_core::storage::immediate::begin_immediate;
use sqlx::SqlitePool;

/// Errors from deciding a candidate; validator refusals are quarantined for operator disposition, not counted as failures.
#[derive(Debug)]
pub enum SweepError {
    /// The durable store could not be read or written.
    Store(sqlx::Error),
    /// The agent run store could not be read.
    Runs(AgentRunStoreError),
    /// The job store could not be read.
    Jobs(JobStoreError),
    /// The filesystem refused the reclaim.
    Scratch(crate::scratch::ScratchError),
}

impl From<sqlx::Error> for SweepError {
    fn from(error: sqlx::Error) -> Self {
        Self::Store(error)
    }
}

impl From<AgentRunStoreError> for SweepError {
    fn from(error: AgentRunStoreError) -> Self {
        Self::Runs(error)
    }
}

impl From<JobStoreError> for SweepError {
    fn from(error: JobStoreError) -> Self {
        Self::Jobs(error)
    }
}

impl From<crate::scratch::ScratchError> for SweepError {
    fn from(error: crate::scratch::ScratchError) -> Self {
        Self::Scratch(error)
    }
}

impl std::fmt::Display for SweepError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Store(error) => write!(formatter, "durable store: {error}"),
            Self::Runs(error) => write!(formatter, "agent run store: {error}"),
            Self::Jobs(error) => write!(formatter, "job store: {error}"),
            Self::Scratch(error) => write!(formatter, "scratch: {error}"),
        }
    }
}

impl SweepError {
    /// Whether the validator quarantined the tree for operator disposition.
    fn is_refusal(&self) -> bool {
        matches!(
            self,
            Self::Scratch(crate::scratch::ScratchError::Unreclaimable { .. })
        )
    }
}

/// How many trees one sweep pass will examine.
pub const SWEEP_MAX_TREES: usize = 512;

/// Maximum trees reclaimed per pass, independent of the candidate limit.
pub const SWEEP_MAX_RECLAIMS: usize = 256;

/// Per-pass time limit in milliseconds; reclamation holds SQLite's writer lock.
pub const SWEEP_WALL_CLOCK_MS: u64 = 30_000;

/// Delay after a failed pass before its short retry.
pub const SWEEP_RETRY_SECONDS: u64 = 15;

/// Consecutive failed-pass retries before waiting for the regular interval.
pub const SWEEP_MAX_CONSECUTIVE_RETRIES: u32 = 3;

/// Per-pass limits; a reached limit is reported as a truncated sweep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SweepBudget {
    /// The maximum number of candidate trees the pass examines.
    pub max_candidates: usize,
    /// The maximum number of trees the pass reclaims.
    pub max_reclaims: usize,
    /// The pass's wall-clock budget, in milliseconds.
    pub wall_clock_ms: u64,
}

impl Default for SweepBudget {
    fn default() -> Self {
        Self {
            max_candidates: SWEEP_MAX_TREES,
            max_reclaims: SWEEP_MAX_RECLAIMS,
            wall_clock_ms: SWEEP_WALL_CLOCK_MS,
        }
    }
}

/// The limit that truncated a sweep pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SweepStop {
    /// The pass examined its maximum number of candidates.
    Candidates,
    /// The pass reclaimed its maximum number of trees.
    Reclaims,
    /// The pass exceeded its wall-clock budget.
    WallClock,
}

impl SweepStop {
    /// A stable, bounded label for the sweep's log line.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Candidates => "candidate_budget",
            Self::Reclaims => "reclaim_budget",
            Self::WallClock => "wall_clock_budget",
        }
    }
}

/// Scratch retention limits; defaults derive from the disposal contract, not population measurements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScratchRetentionPolicy {
    /// Whether the sweep runs at all. Off means the sweep never fires; the
    /// existing event-driven reclaimers are unaffected either way.
    pub enabled: bool,
    /// Age, in days, past which an idle session's tree is reclaimable.
    pub retention_days: u32,
    /// How often the sweep runs, in minutes.
    pub sweep_interval_minutes: u32,
    /// How long a tree whose digest matches no durable session is left alone
    /// before it is reclaimed as an orphan, in hours.
    pub orphan_grace_hours: u32,
}

impl Default for ScratchRetentionPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            retention_days: codegg_config::SCRATCH_RETENTION_DAYS_DEFAULT,
            sweep_interval_minutes: codegg_config::SCRATCH_SWEEP_INTERVAL_MINUTES_DEFAULT,
            orphan_grace_hours: codegg_config::SCRATCH_ORPHAN_GRACE_HOURS_DEFAULT,
        }
    }
}

impl From<&codegg_config::ScratchConfig> for ScratchRetentionPolicy {
    fn from(config: &codegg_config::ScratchConfig) -> Self {
        let effective = config.effective();
        Self {
            enabled: effective.enabled,
            retention_days: effective.retention_days,
            sweep_interval_minutes: effective.sweep_interval_minutes,
            orphan_grace_hours: effective.orphan_grace_hours,
        }
    }
}

/// What one sweep pass did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScratchSweepReport {
    /// The candidates the sweep examined.
    pub candidates: usize,
    /// Trees reclaimed after their session exceeds the idle-retention window.
    pub reclaimed_idle: usize,
    /// Trees reclaimed after deletion-time cleanup was blocked by active work.
    pub reclaimed_deleted: usize,
    /// Trees reclaimed because no durable session matched them.
    pub reclaimed_orphan: usize,
    /// Candidates refused because the lease was held.
    pub skipped_leased: usize,
    /// Candidates refused because the session was not idle yet.
    pub skipped_active: usize,
    /// Trees already removed by a concurrent reclaimer.
    pub vanished: usize,
    /// Candidates the sweep could not reclaim.
    pub failed: usize,
    /// Validator refusals quarantined for operator disposition.
    pub refused: usize,
    /// Bound that stopped the pass, if any.
    pub stopped: Option<SweepStop>,
}

impl ScratchSweepReport {
    /// The number of trees the pass removed.
    pub fn reclaimed_total(&self) -> usize {
        self.reclaimed_idle + self.reclaimed_deleted + self.reclaimed_orphan
    }
}

/// The durable facts one sweep pass reads.
#[derive(Debug, Clone)]
struct SessionRow {
    id: String,
    time_updated: i64,
    deleted: bool,
}

/// What the per-candidate transaction decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IdleOutcome {
    /// The tree was reclaimed.
    Reclaimed,
    /// The tree was reclaimed from a soft-deleted session.
    ReclaimedDeleted,
    /// The session is absent or not live.
    Gone,
    /// The session was active again by the time the lock was held.
    NotIdle,
    /// Something is still using the session's tree.
    Leased,
    /// The tree was already gone when the sweep reached it.
    Vanished,
}

/// Run one bounded, idempotent pass with production limits.
pub async fn sweep_scratch_once(
    pool: &SqlitePool,
    runs: &dyn AgentRunStore,
    jobs: &dyn JobStore,
    policy: ScratchRetentionPolicy,
    now_ms: i64,
) -> ScratchSweepReport {
    sweep_scratch_once_with_budget(pool, runs, jobs, policy, now_ms, SweepBudget::default()).await
}

/// Run one pass with explicit limits and report the first reached bound.
pub async fn sweep_scratch_once_with_budget(
    pool: &SqlitePool,
    runs: &dyn AgentRunStore,
    jobs: &dyn JobStore,
    policy: ScratchRetentionPolicy,
    now_ms: i64,
    budget: SweepBudget,
) -> ScratchSweepReport {
    let mut report = ScratchSweepReport::default();
    if !policy.enabled {
        return report;
    }
    let retention_ms = i64::from(policy.retention_days) * 24 * 60 * 60 * 1000;
    let grace_ms = i64::from(policy.orphan_grace_hours) * 60 * 60 * 1000;
    let started = std::time::Instant::now();

    let sessions = match load_sessions(pool).await {
        Ok(sessions) => sessions,
        Err(error) => {
            tracing::warn!(%error, "scratch sweep could not read the session set");
            report.failed += 1;
            return report;
        }
    };

    // Hash durable session IDs to match owned trees; the one-way digest cannot be inverted.
    let owned: HashSet<String> = sessions
        .iter()
        .map(|session| crate::scratch::session_scratch_digest_hex(&session.id))
        .collect();

    for session in sessions.iter() {
        if !session.deleted && now_ms.saturating_sub(session.time_updated) < retention_ms {
            report.skipped_active += 1;
            continue;
        }
        match check_sweep_bounds(&mut report, started, budget) {
            Ok(()) => {}
            Err(stop) => {
                report.stopped = Some(stop);
                break;
            }
        }
        report.candidates += 1;
        match reclaim_session_scratch_for_sweep(pool, runs, jobs, &session.id, retention_ms, now_ms)
            .await
        {
            Ok(IdleOutcome::Reclaimed) => report.reclaimed_idle += 1,
            Ok(IdleOutcome::ReclaimedDeleted) => report.reclaimed_deleted += 1,
            Ok(IdleOutcome::Leased) => report.skipped_leased += 1,
            Ok(IdleOutcome::NotIdle) => report.skipped_active += 1,
            Ok(IdleOutcome::Vanished) => report.vanished += 1,
            Ok(IdleOutcome::Gone) => {}
            Err(error) if error.is_refusal() => {
                // The automatic path refuses this tree. The operator
                // disposition is how a human disposes of it.
                report.refused += 1;
            }
            Err(error) => {
                report.failed += 1;
                tracing::warn!(
                    session_id = %session.id,
                    %error,
                    "scratch sweep could not reclaim a session's tree"
                );
            }
        }
    }

    // The orphan grace period covers trees whose durable session row is not yet visible.
    let trees = match crate::scratch::enumerate_session_scratch_trees(true, SWEEP_MAX_TREES) {
        Ok(trees) => trees,
        Err(error) => {
            tracing::warn!(%error, "scratch sweep could not enumerate the sessions root");
            report.failed += 1;
            return report;
        }
    };
    // A live tree and its tombstone share a digest, so attempt each digest once per pass.
    let mut attempted: HashSet<String> = HashSet::new();
    for tree in trees {
        if owned.contains(&tree.digest) {
            continue;
        }
        let Some(modified_ms) = tree.modified_ms else {
            // A tree whose mtime cannot be read has no creation time to
            // compare the grace period against, so it is left alone.
            continue;
        };
        if now_ms.saturating_sub(modified_ms) < grace_ms {
            continue;
        }
        if !attempted.insert(tree.digest.clone()) {
            continue;
        }
        match check_sweep_bounds(&mut report, started, budget) {
            Ok(()) => {}
            Err(stop) => {
                report.stopped = Some(stop);
                break;
            }
        }
        report.candidates += 1;
        match crate::scratch::reclaim_session_scratch_by_digest(&tree.digest) {
            Ok(true) => report.reclaimed_orphan += 1,
            Ok(false) => report.vanished += 1,
            Err(crate::scratch::ScratchError::Unreclaimable { .. }) => {
                // Quarantine validator refusals for operator disposition, not as sweep failures.
                report.refused += 1;
            }
            Err(error) => {
                report.failed += 1;
                tracing::warn!(
                    digest = %tree.digest,
                    %error,
                    "scratch sweep could not reclaim an orphaned tree"
                );
            }
        }
    }

    report
}

/// Return the first reached limit so the caller can report a truncated pass.
fn check_sweep_bounds(
    report: &mut ScratchSweepReport,
    started: std::time::Instant,
    budget: SweepBudget,
) -> Result<(), SweepStop> {
    if report.candidates >= budget.max_candidates {
        return Err(SweepStop::Candidates);
    }
    if report.reclaimed_total() >= budget.max_reclaims {
        return Err(SweepStop::Reclaims);
    }
    if started.elapsed() >= std::time::Duration::from_millis(budget.wall_clock_ms) {
        return Err(SweepStop::WallClock);
    }
    Ok(())
}

/// Read durable sessions, including deleted sessions whose trees remain owned.
async fn load_sessions(pool: &SqlitePool) -> Result<Vec<SessionRow>, sqlx::Error> {
    let rows: Vec<(String, i64, Option<i64>)> =
        sqlx::query_as("SELECT id, time_updated, time_deleted FROM session")
            .fetch_all(pool)
            .await?;
    Ok(rows
        .into_iter()
        .map(|(id, time_updated, time_deleted)| SessionRow {
            id,
            time_updated,
            deleted: time_deleted.is_some(),
        })
        .collect())
}

/// Decide and reclaim one candidate under an immediate writer transaction.
async fn reclaim_session_scratch_for_sweep(
    pool: &SqlitePool,
    runs: &dyn AgentRunStore,
    jobs: &dyn JobStore,
    session_id: &str,
    retention_ms: i64,
    now_ms: i64,
) -> Result<IdleOutcome, SweepError> {
    let mut tx = begin_immediate(pool).await?;

    // The no-op update claims the row; concurrent delete or restore waits or wins first.
    let claimed = sqlx::query("UPDATE session SET time_updated = time_updated WHERE id = ?")
        .bind(session_id)
        .execute(&mut **tx)
        .await?;
    if claimed.rows_affected() == 0 {
        drop(tx);
        return Ok(IdleOutcome::Gone);
    }

    // Recheck activity and deletion state under the writer lock.
    let row: Option<(i64, Option<i64>)> =
        sqlx::query_as("SELECT time_updated, time_deleted FROM session WHERE id = ?")
            .bind(session_id)
            .fetch_optional(&mut **tx)
            .await?;
    let Some((time_updated, time_deleted)) = row else {
        drop(tx);
        return Ok(IdleOutcome::Gone);
    };
    let deleted = time_deleted.is_some();
    // A live session inside the retention window keeps its tree. A soft-
    // deleted session does not wait out the window: the session is gone.
    if !deleted && now_ms.saturating_sub(time_updated) < retention_ms {
        drop(tx);
        return Ok(IdleOutcome::NotIdle);
    }

    // Accepted turn receipts, non-terminal runs, and non-terminal jobs lease this tree.
    if !session_tree_is_reclaimable(&mut tx, runs, jobs, session_id).await? {
        drop(tx);
        return Ok(IdleOutcome::Leased);
    }

    // The reclaim runs inside the transaction: the writer lock is what makes
    // the decision above safe to act on.
    let removed = crate::scratch::reclaim_session_scratch_dir(session_id)?;
    tx.commit_with(SweepError::Store).await?;
    Ok(if !removed {
        IdleOutcome::Vanished
    } else if deleted {
        IdleOutcome::ReclaimedDeleted
    } else {
        IdleOutcome::Reclaimed
    })
}

/// Check for active work while holding the writer lock, so admission cannot race reclamation.
async fn session_tree_is_reclaimable(
    conn: &mut sqlx::SqliteConnection,
    runs: &dyn AgentRunStore,
    jobs: &dyn JobStore,
    session_id: &str,
) -> Result<bool, SweepError> {
    if session_has_accepted_turn(conn, session_id).await? {
        return Ok(false);
    }
    let run_records = runs.list_by_session(session_id).await?;
    if run_records.iter().any(|run| !run.status.is_terminal()) {
        return Ok(false);
    }
    let job_records = jobs
        .list_job_records(JobStoreQuery {
            session_id: Some(session_id.to_string()),
            // Interrupted jobs remain non-terminal because recovery can requeue them.
            states: JobState::non_terminal_states(),
            limit: Some(1),
            ..Default::default()
        })
        .await?;
    Ok(job_records.is_empty())
}

/// Find the durable session that owns a tree's digest, if any.
async fn session_owning_digest(
    pool: &SqlitePool,
    digest_hex: &str,
) -> Result<Option<String>, SweepError> {
    let ids: Vec<String> = sqlx::query_scalar("SELECT id FROM session")
        .fetch_all(pool)
        .await?;
    Ok(ids
        .into_iter()
        .find(|id| crate::scratch::session_scratch_digest_hex(id) == digest_hex))
}

/// Check the durable turn-admission receipt under the sweep transaction's writer lock.
async fn session_has_accepted_turn(
    conn: &mut sqlx::SqliteConnection,
    session_id: &str,
) -> Result<bool, sqlx::Error> {
    let accepted: i64 = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM turn_admission_receipt \
         WHERE session_id = ? AND status = 'accepted')",
    )
    .bind(session_id)
    .fetch_one(conn)
    .await?;
    Ok(accepted == 1)
}

/// What one operator reclaim attempt decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperatorReclaimOutcome {
    /// The opaque digest that names the tree.
    pub digest: String,
    /// The number of entries the tree held.
    pub entry_count: u64,
    /// The total size of the tree's regular files.
    pub byte_count: u64,
    /// Whether the tree exists at all.
    pub present: bool,
    /// Whether the tree is parked under a reclaim tombstone, which means the
    /// automatic path already refused it at least once.
    pub quarantined: bool,
    /// The automatic reclaim path's verdict for the tree's entries.
    pub reclaimable: bool,
    /// Which rule the automatic path refused on, when it did.
    pub refusal: Option<crate::scratch::ReclaimRefusal>,
    /// Whether the tree was removed.
    pub removed: bool,
    /// Whether the operator action refused because the tree is still in use.
    pub leased: bool,
}

/// Reclaim a scratch tree by opaque digest under explicit operator action.
///
/// This path relaxes entry-content refusals but still requires daemon ownership,
/// containment, and an idle lease. With `apply = false`, it reports without removal.
pub async fn reclaim_session_scratch_for_operator(
    pool: &SqlitePool,
    runs: &dyn AgentRunStore,
    jobs: &dyn JobStore,
    digest_hex: &str,
    apply: bool,
) -> Result<OperatorReclaimOutcome, SweepError> {
    // The digest is an opaque handle, not a filesystem path.
    crate::scratch::decode_scratch_digest(digest_hex)?;

    let usage = crate::scratch::preview_session_scratch(digest_hex)?;
    let mut outcome = OperatorReclaimOutcome {
        digest: digest_hex.to_string(),
        entry_count: usage.file_count + usage.directory_count,
        byte_count: usage.total_bytes,
        present: !usage.vanished,
        quarantined: usage.quarantined,
        // Remove only on a positive reclaimability result; partial reads remain unknown.
        reclaimable: usage.reclaimable == Some(true),
        refusal: usage.refusal,
        removed: false,
        leased: false,
    };
    if usage.vanished {
        return Ok(outcome);
    }

    let owner = session_owning_digest(pool, digest_hex).await?;

    // Check the lease and reclaim under the same writer lock.
    let mut tx = begin_immediate(pool).await?;
    if let Some(session_id) = owner.as_deref() {
        if !session_tree_is_reclaimable(&mut tx, runs, jobs, session_id).await? {
            drop(tx);
            outcome.leased = true;
            return Ok(outcome);
        }
    }
    if !apply {
        drop(tx);
        return Ok(outcome);
    }
    let removed = match crate::scratch::reclaim_session_scratch_for_operator(digest_hex) {
        Ok(removed) => removed,
        Err(crate::scratch::ScratchError::Unreclaimable { reason, .. }) => {
            // Preserve the validator's refusal reason without counting it as a sweep failure.
            outcome.refusal = Some(reason);
            false
        }
        Err(error) => return Err(error.into()),
    };
    tx.commit_with(SweepError::Store).await?;
    outcome.removed = removed;
    Ok(outcome)
}

/// Spawn the bounded periodic retention task over daemon-owned scratch trees.
pub fn spawn_scratch_sweep(
    pool: SqlitePool,
    runs: Arc<dyn AgentRunStore>,
    jobs: Arc<dyn JobStore>,
    policy: ScratchRetentionPolicy,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        if !policy.enabled {
            return;
        }
        let interval = Duration::from_secs(u64::from(policy.sweep_interval_minutes) * 60);
        let mut ticker = tokio::time::interval(interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut consecutive_failures: u32 = 0;
        loop {
            ticker.tick().await;
            let report = sweep_scratch_once(
                &pool,
                runs.as_ref(),
                jobs.as_ref(),
                policy,
                chrono::Utc::now().timestamp_millis(),
            )
            .await;
            if report.reclaimed_total() > 0
                || report.refused > 0
                || report.failed > 0
                || report.stopped.is_some()
            {
                tracing::info!(
                    candidates = report.candidates,
                    reclaimed_idle = report.reclaimed_idle,
                    reclaimed_deleted = report.reclaimed_deleted,
                    reclaimed_orphan = report.reclaimed_orphan,
                    skipped_leased = report.skipped_leased,
                    skipped_active = report.skipped_active,
                    vanished = report.vanished,
                    refused = report.refused,
                    failed = report.failed,
                    stopped = report.stopped.map(SweepStop::as_str),
                    "scratch retention sweep completed"
                );
            }
            // Retry transient store failures shortly, with a bounded count to prevent a busy loop.
            if report.failed > 0 {
                consecutive_failures = consecutive_failures.saturating_add(1);
                if consecutive_failures <= SWEEP_MAX_CONSECUTIVE_RETRIES {
                    tokio::time::sleep(Duration::from_secs(SWEEP_RETRY_SECONDS)).await;
                    continue;
                }
            } else {
                consecutive_failures = 0;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use codegg_core::agent_run::{
        AgentRunBudget, AgentRunStore, InMemoryAgentRunStore, NewAgentRun, NewAgentTask,
    };
    use codegg_core::identity::{AgentRunId, AgentTaskId, ProjectId};
    use codegg_core::jobs::{
        IdempotencyClass, InMemoryJobStore, JobKind, JobPriority, JobSource, NewJob,
        ResourceRequest, RetryPolicy, SqliteJobStore,
    };
    use codegg_core::session::{CreateSession, SessionStore};
    use codegg_core::workspace::WorkspaceId;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use std::str::FromStr;

    const DAY_MS: i64 = 24 * 60 * 60 * 1000;

    /// Redirect this test to a thread-local temporary scratch root.
    fn scratch_root(label: &str) -> crate::scratch::TestScratchRoot {
        crate::scratch::isolated_scratch_root(label)
    }

    async fn sweep_pool() -> SqlitePool {
        let url = format!(
            "file:scratch-sweep-{}?mode=memory&cache=shared",
            uuid::Uuid::new_v4().simple()
        );
        let options = SqliteConnectOptions::from_str(&url)
            .expect("valid sqlite url")
            .create_if_missing(true)
            .foreign_keys(true)
            .busy_timeout(std::time::Duration::from_secs(5));
        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(options)
            .await
            .expect("sqlite pool");
        codegg_core::session::schema::migrate(&pool)
            .await
            .expect("session schema");
        pool
    }

    async fn create_session(pool: &SqlitePool) -> String {
        let store = SessionStore::new(pool.clone());
        let session = store
            .create(CreateSession {
                project_id: format!("scratch-sweep-project-{}", uuid::Uuid::new_v4()),
                directory: std::env::temp_dir().to_string_lossy().into_owned(),
                title: Some("scratch sweep test".into()),
                ..Default::default()
            })
            .await
            .expect("create session");
        session.id
    }

    /// Backdate a session's last activity by `age_ms`.
    async fn set_activity(pool: &SqlitePool, session_id: &str, age_ms: i64) {
        let now = chrono::Utc::now().timestamp_millis();
        sqlx::query("UPDATE session SET time_updated = ? WHERE id = ?")
            .bind(now - age_ms)
            .bind(session_id)
            .execute(pool)
            .await
            .expect("backdate the session");
    }

    /// Mark a session as soft-deleted, the way the event-driven
    /// reclaimer sees it.
    async fn soft_delete(pool: &SqlitePool, session_id: &str) {
        let now = chrono::Utc::now().timestamp_millis();
        sqlx::query("UPDATE session SET time_deleted = ? WHERE id = ?")
            .bind(now)
            .bind(session_id)
            .execute(pool)
            .await
            .expect("soft-delete the session");
    }

    /// Restore a soft-deleted session, the way the restore path does.
    async fn restore(pool: &SqlitePool, session_id: &str) {
        sqlx::query("UPDATE session SET time_deleted = NULL WHERE id = ?")
            .bind(session_id)
            .execute(pool)
            .await
            .expect("restore the session");
    }

    fn policy() -> ScratchRetentionPolicy {
        ScratchRetentionPolicy {
            enabled: true,
            retention_days: 14,
            sweep_interval_minutes: 360,
            orphan_grace_hours: 24,
        }
    }

    fn active_test_job(session_id: &str) -> NewJob {
        NewJob {
            workspace_id: WorkspaceId::new_unchecked("scratch-sweep-workspace"),
            session_id: Some(session_id.to_string()),
            turn_id: None,
            kind: JobKind::Test,
            source: JobSource::Interactive,
            priority: JobPriority::Interactive,
            payload: codegg_core::jobs::JobPayload::Test {
                command: "cargo test".into(),
                argv: vec!["cargo".into(), "test".into()],
                cwd: None,
                scope: None,
                parent_run_id: None,
                sandbox_profile: None,
                network_intent: codegg_core::approval::NetworkIntent::LegacyUnrestricted,
            },
            resource_request: ResourceRequest::for_kind(JobKind::Test),
            timeout: None,
            retry_policy: RetryPolicy::no_retry(),
            idempotency: IdempotencyClass::SafeRepeat,
            not_before: None,
            deadline: None,
            schedule_id: None,
            depends_on: Vec::new(),
            parent_job_id: None,
            parent_attempt_id: None,
            parent_call_id: None,
            parent_program_id: None,
            parent_instruction_sequence: None,
            relation_kind: None,
            target: Default::default(),
        }
    }

    /// Accept a turn for a session, which leases its scratch tree.
    async fn accept_turn(pool: &SqlitePool, session_id: &str) {
        let now = chrono::Utc::now().timestamp_millis();
        sqlx::query(
            "INSERT INTO turn_admission_receipt (submission_id, session_id, principal_id, \
             turn_id, request_sha256, status, accepted_at_ms, updated_at_ms) \
             VALUES (?, ?, ?, ?, ?, 'accepted', ?, ?)",
        )
        .bind(format!("submission-{session_id}"))
        .bind(session_id)
        .bind("local-owner")
        .bind(format!("turn-{session_id}"))
        .bind("0".repeat(64))
        .bind(now)
        .bind(now)
        .execute(pool)
        .await
        .expect("accept a turn");
    }

    /// Start a delegated run for a session, which leases its scratch tree.
    async fn start_run(runs: &InMemoryAgentRunStore, session_id: &str) {
        let task = NewAgentTask {
            task_id: AgentTaskId::new(),
            parent_task_id: None,
            originating_session_id: session_id.to_string(),
            originating_turn_id: Some(format!("turn-{session_id}")),
            project_id: ProjectId::new(),
            repository_id: None,
            workspace_id: WorkspaceId::new_unchecked("scratch-sweep-workspace"),
            requested_agent: "general".into(),
            delegation_key: format!("scratch-sweep-{session_id}"),
            request_fingerprint: format!("scratch-sweep-{session_id}"),
            description: "a leased delegated run".into(),
        };
        let run = NewAgentRun {
            run_id: AgentRunId::new(),
            parent_run_id: None,
            depth: 1,
            workspace_id: WorkspaceId::new_unchecked("scratch-sweep-workspace"),
            agent_name: "general".into(),
            agent_digest: Some("digest".into()),
            provider: "openai".into(),
            model: "model".into(),
            authority_digest: "authority".into(),
            budget: AgentRunBudget {
                max_tool_calls: Some(10),
                ..Default::default()
            },
            shared_scratch: Vec::new(),
        };
        runs.create_or_get(task, run)
            .await
            .expect("start a delegated run");
    }

    /// The sweep reclaims a tree whose session has been idle past the window.
    #[tokio::test]
    async fn the_sweep_reclaims_an_idle_session_tree() {
        let _root = scratch_root("the-sweep-reclaims-an-id");
        let pool = sweep_pool().await;
        let runs = InMemoryAgentRunStore::new();
        let jobs = InMemoryJobStore::new();
        let session_id = create_session(&pool).await;
        let root = crate::scratch::session_scratch_dir(&session_id).expect("create the tree");
        std::fs::write(root.join("artifact.bin"), b"hello").expect("write an artifact");
        set_activity(&pool, &session_id, 30 * DAY_MS).await;

        let report = sweep_scratch_once(
            &pool,
            &runs,
            &jobs,
            policy(),
            chrono::Utc::now().timestamp_millis(),
        )
        .await;

        assert_eq!(report.reclaimed_idle, 1, "report: {report:?}");
        assert!(!root.exists(), "the idle tree is reclaimed");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A session that was active recently is left alone, whatever the tree
    /// holds.
    #[tokio::test]
    async fn the_sweep_leaves_an_active_session_tree() {
        let _root = scratch_root("the-sweep-leaves-an-acti");
        let pool = sweep_pool().await;
        let runs = InMemoryAgentRunStore::new();
        let jobs = InMemoryJobStore::new();
        let session_id = create_session(&pool).await;
        let root = crate::scratch::session_scratch_dir(&session_id).expect("create the tree");
        set_activity(&pool, &session_id, DAY_MS).await;

        let report = sweep_scratch_once(
            &pool,
            &runs,
            &jobs,
            policy(),
            chrono::Utc::now().timestamp_millis(),
        )
        .await;

        assert_eq!(report.reclaimed_idle, 0, "report: {report:?}");
        assert_eq!(report.skipped_active, 1, "report: {report:?}");
        assert!(root.exists(), "an active session keeps its tree");
        let _ = crate::scratch::reclaim_session_scratch_dir(&session_id);
    }

    /// An accepted turn leases the session's tree, even when the session has
    /// been idle long enough.
    #[tokio::test]
    async fn the_sweep_refuses_a_leased_session_tree() {
        let _root = scratch_root("the-sweep-refuses-a-leas");
        let pool = sweep_pool().await;
        let runs = InMemoryAgentRunStore::new();
        let jobs = InMemoryJobStore::new();
        let session_id = create_session(&pool).await;
        let root = crate::scratch::session_scratch_dir(&session_id).expect("create the tree");
        set_activity(&pool, &session_id, 30 * DAY_MS).await;
        accept_turn(&pool, &session_id).await;

        let report = sweep_scratch_once(
            &pool,
            &runs,
            &jobs,
            policy(),
            chrono::Utc::now().timestamp_millis(),
        )
        .await;

        assert_eq!(report.reclaimed_idle, 0, "report: {report:?}");
        assert_eq!(report.skipped_leased, 1, "report: {report:?}");
        assert!(root.exists(), "a leased tree is not reclaimed");
        let _ = crate::scratch::reclaim_session_scratch_dir(&session_id);
    }

    /// A non-terminal delegated run leases the session's tree too.
    #[tokio::test]
    async fn the_sweep_refuses_a_session_with_a_non_terminal_run() {
        let _root = scratch_root("the-sweep-refuses-a-sess");
        let pool = sweep_pool().await;
        let runs = InMemoryAgentRunStore::new();
        let jobs = InMemoryJobStore::new();
        let session_id = create_session(&pool).await;
        let root = crate::scratch::session_scratch_dir(&session_id).expect("create the tree");
        set_activity(&pool, &session_id, 30 * DAY_MS).await;
        start_run(&runs, &session_id).await;

        let report = sweep_scratch_once(
            &pool,
            &runs,
            &jobs,
            policy(),
            chrono::Utc::now().timestamp_millis(),
        )
        .await;

        assert_eq!(report.reclaimed_idle, 0, "report: {report:?}");
        assert_eq!(report.skipped_leased, 1, "report: {report:?}");
        assert!(root.exists(), "a tree with a live run is not reclaimed");
        let _ = crate::scratch::reclaim_session_scratch_dir(&session_id);
    }

    /// A non-terminal job leases the session's tree too.
    #[tokio::test]
    async fn the_sweep_refuses_a_session_with_a_non_terminal_job() {
        let _root = scratch_root("the-sweep-refuses-a-sess");
        let pool = sweep_pool().await;
        let runs = InMemoryAgentRunStore::new();
        let jobs = InMemoryJobStore::new();
        let session_id = create_session(&pool).await;
        let root = crate::scratch::session_scratch_dir(&session_id).expect("create the tree");
        set_activity(&pool, &session_id, 30 * DAY_MS).await;
        jobs.create_job(active_test_job(&session_id))
            .await
            .expect("create a job");

        let report = sweep_scratch_once(
            &pool,
            &runs,
            &jobs,
            policy(),
            chrono::Utc::now().timestamp_millis(),
        )
        .await;

        assert_eq!(report.reclaimed_idle, 0, "report: {report:?}");
        assert_eq!(report.skipped_leased, 1, "report: {report:?}");
        assert!(root.exists(), "a tree with live work is not reclaimed");
        let _ = crate::scratch::reclaim_session_scratch_dir(&session_id);
    }

    /// Interrupted jobs remain leases because scheduler recovery can requeue them.
    #[tokio::test]
    async fn the_sweep_refuses_a_session_with_an_interrupted_job() {
        let _root = scratch_root("the-sweep-refuses-an-int");
        let pool = sweep_pool().await;
        let runs = InMemoryAgentRunStore::new();
        let jobs = SqliteJobStore::new(pool.clone());
        let session_id = create_session(&pool).await;
        let root = crate::scratch::session_scratch_dir(&session_id).expect("create the tree");
        set_activity(&pool, &session_id, 30 * DAY_MS).await;
        let record = jobs
            .create_job(active_test_job(&session_id))
            .await
            .expect("create a job");
        sqlx::query("UPDATE job SET state = 'interrupted' WHERE id = ?")
            .bind(record.job_id.as_str())
            .execute(&pool)
            .await
            .expect("mark the job interrupted");

        let report = sweep_scratch_once(
            &pool,
            &runs,
            &jobs,
            policy(),
            chrono::Utc::now().timestamp_millis(),
        )
        .await;

        assert_eq!(report.reclaimed_idle, 0, "report: {report:?}");
        assert_eq!(report.skipped_leased, 1, "report: {report:?}");
        assert!(
            root.exists(),
            "a tree with an interrupted job is not reclaimed"
        );
        let _ = crate::scratch::reclaim_session_scratch_dir(&session_id);
    }

    /// Retry deletion-time reclamation immediately when active work had blocked it.
    #[tokio::test]
    async fn the_sweep_reclaims_a_soft_deleted_session_tree() {
        let _root = scratch_root("the-sweep-reclaims-a-sof");
        let pool = sweep_pool().await;
        let runs = InMemoryAgentRunStore::new();
        let jobs = InMemoryJobStore::new();
        let session_id = create_session(&pool).await;
        let root = crate::scratch::session_scratch_dir(&session_id).expect("create the tree");
        std::fs::write(root.join("artifact.bin"), b"hello").expect("write an artifact");
        soft_delete(&pool, &session_id).await;

        let report = sweep_scratch_once(
            &pool,
            &runs,
            &jobs,
            policy(),
            chrono::Utc::now().timestamp_millis(),
        )
        .await;

        assert_eq!(report.reclaimed_deleted, 1, "report: {report:?}");
        assert_eq!(report.reclaimed_orphan, 0, "report: {report:?}");
        assert!(!root.exists(), "the deleted session's tree is reclaimed");
    }

    /// A soft-deleted session whose work is still running keeps its tree.
    #[tokio::test]
    async fn the_sweep_refuses_a_deleted_session_with_live_work() {
        let _root = scratch_root("the-sweep-refuses-a-dele");
        let pool = sweep_pool().await;
        let runs = InMemoryAgentRunStore::new();
        let jobs = InMemoryJobStore::new();
        let session_id = create_session(&pool).await;
        let root = crate::scratch::session_scratch_dir(&session_id).expect("create the tree");
        soft_delete(&pool, &session_id).await;
        jobs.create_job(active_test_job(&session_id))
            .await
            .expect("create a job");

        let report = sweep_scratch_once(
            &pool,
            &runs,
            &jobs,
            policy(),
            chrono::Utc::now().timestamp_millis(),
        )
        .await;

        assert_eq!(report.reclaimed_deleted, 0, "report: {report:?}");
        assert_eq!(report.skipped_leased, 1, "report: {report:?}");
        assert!(root.exists(), "a tree with live work is not reclaimed");
        let _ = crate::scratch::reclaim_session_scratch_dir(&session_id);
    }

    /// A session restored before the sweep is live again, so the retention
    /// window protects it.
    #[tokio::test]
    async fn the_sweep_leaves_a_restored_session_alone() {
        let _root = scratch_root("the-sweep-leaves-a-resto");
        let pool = sweep_pool().await;
        let runs = InMemoryAgentRunStore::new();
        let jobs = InMemoryJobStore::new();
        let session_id = create_session(&pool).await;
        let root = crate::scratch::session_scratch_dir(&session_id).expect("create the tree");
        soft_delete(&pool, &session_id).await;
        restore(&pool, &session_id).await;
        set_activity(&pool, &session_id, 0).await;

        let report = sweep_scratch_once(
            &pool,
            &runs,
            &jobs,
            policy(),
            chrono::Utc::now().timestamp_millis(),
        )
        .await;

        assert_eq!(report.reclaimed_idle, 0, "report: {report:?}");
        assert_eq!(report.reclaimed_deleted, 0, "report: {report:?}");
        assert_eq!(report.skipped_active, 1, "report: {report:?}");
        assert!(root.exists(), "a restored session keeps its tree");
        let _ = crate::scratch::reclaim_session_scratch_dir(&session_id);
    }

    /// A tree that is already gone is recorded as vanished, and it does not
    /// fail the pass.
    #[tokio::test]
    async fn the_sweep_records_a_tree_that_vanished() {
        let _root = scratch_root("the-sweep-records-a-tree");
        let pool = sweep_pool().await;
        let runs = InMemoryAgentRunStore::new();
        let jobs = InMemoryJobStore::new();
        let session_id = create_session(&pool).await;
        // No tree at all: the session exists, its scratch does not.
        set_activity(&pool, &session_id, 30 * DAY_MS).await;

        let report = sweep_scratch_once(
            &pool,
            &runs,
            &jobs,
            policy(),
            chrono::Utc::now().timestamp_millis(),
        )
        .await;

        assert_eq!(report.vanished, 1, "report: {report:?}");
        assert_eq!(report.failed, 0, "report: {report:?}");
        assert_eq!(report.reclaimed_idle, 0, "report: {report:?}");
    }

    /// Backdate a tree's own modification time, so the orphan grace period
    /// can be exercised without waiting a day.
    #[cfg(unix)]
    fn backdate_tree(path: &std::path::Path, age_ms: i64) {
        let modified = std::time::SystemTime::UNIX_EPOCH
            + std::time::Duration::from_millis(
                (chrono::Utc::now().timestamp_millis() - age_ms).max(0) as u64,
            );
        let times = std::fs::FileTimes::new().set_modified(modified);
        std::fs::File::open(path)
            .expect("open the tree root")
            .set_times(times)
            .expect("backdate the tree");
    }

    /// A tree whose digest matches no durable session is an orphan, and the
    /// sweep reclaims it once the grace period has passed.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_sweep_reclaims_an_orphan_tree_after_the_grace_period() {
        let _root = scratch_root("the-sweep-reclaims-an-or");
        let pool = sweep_pool().await;
        let runs = InMemoryAgentRunStore::new();
        let jobs = InMemoryJobStore::new();
        // A tree with no session row at all.
        let orphan_id = format!("orphan-{}", uuid::Uuid::new_v4());
        let root = crate::scratch::session_scratch_dir(&orphan_id).expect("create the tree");
        backdate_tree(&root, 48 * 60 * 60 * 1000);

        let report = sweep_scratch_once(
            &pool,
            &runs,
            &jobs,
            policy(),
            chrono::Utc::now().timestamp_millis(),
        )
        .await;

        assert_eq!(report.reclaimed_orphan, 1, "report: {report:?}");
        assert!(!root.exists(), "the orphan tree is reclaimed");
    }

    /// The tombstone names the sessions root holds for one digest.
    fn tombstone_names(sessions_root: &std::path::Path, digest_hex: &str) -> Vec<String> {
        let prefix = format!(".reclaim-{digest_hex}-");
        let Ok(entries) = std::fs::read_dir(sessions_root) else {
            return Vec::new();
        };
        let mut names = entries
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(&prefix))
            .collect::<Vec<_>>();
        names.sort();
        names
    }

    /// Permanent validator refusals are quarantined and do not trigger pass retries.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_permanently_refused_orphan_is_refused_not_failed_and_keeps_its_name() {
        let _root = scratch_root("refused-orphan");
        let pool = sweep_pool().await;
        let runs = InMemoryAgentRunStore::new();
        let jobs = InMemoryJobStore::new();
        let orphan_id = format!("orphan-{}", uuid::Uuid::new_v4());
        let root = crate::scratch::session_scratch_dir(&orphan_id).expect("create the tree");
        // Entries without an owner record cannot be proven daemon-owned, so validation refuses them.
        std::fs::remove_file(root.join(crate::scratch::OWNER_RECORD_NAME))
            .expect("drop the owner record");
        std::fs::write(root.join("artifact.bin"), b"hello").expect("write an artifact");
        backdate_tree(&root, 48 * 60 * 60 * 1000);
        let sessions_root = root.parent().expect("the sessions root").to_path_buf();
        let digest_hex = crate::scratch::session_scratch_digest_hex(&orphan_id);

        let mut names_after_first_pass: Option<Vec<String>> = None;
        for pass in 1..=2 {
            let report = sweep_scratch_once(
                &pool,
                &runs,
                &jobs,
                policy(),
                chrono::Utc::now().timestamp_millis(),
            )
            .await;

            assert_eq!(report.failed, 0, "pass {pass} must not fail: {report:?}");
            assert_eq!(
                report.refused, 1,
                "pass {pass} must count the refusal: {report:?}"
            );

            let names = tombstone_names(&sessions_root, &digest_hex);
            assert_eq!(
                names.len(),
                1,
                "pass {pass} must leave exactly one tombstone: {names:?}"
            );
            match &names_after_first_pass {
                None => names_after_first_pass = Some(names),
                Some(previous) => assert_eq!(
                    previous, &names,
                    "the tombstone's name must be stable across passes"
                ),
            }
        }
    }

    /// The orphan grace period protects trees before their durable session row is visible.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_sweep_leaves_an_orphan_inside_the_grace_period() {
        let _root = scratch_root("the-sweep-leaves-an-orph");
        let pool = sweep_pool().await;
        let runs = InMemoryAgentRunStore::new();
        let jobs = InMemoryJobStore::new();
        let orphan_id = format!("orphan-{}", uuid::Uuid::new_v4());
        let root = crate::scratch::session_scratch_dir(&orphan_id).expect("create the tree");
        backdate_tree(&root, 60 * 1000);

        let report = sweep_scratch_once(
            &pool,
            &runs,
            &jobs,
            policy(),
            chrono::Utc::now().timestamp_millis(),
        )
        .await;

        assert_eq!(report.reclaimed_orphan, 0, "report: {report:?}");
        assert!(
            root.exists(),
            "an orphan inside the grace period is left alone"
        );
        let _ = crate::scratch::reclaim_session_scratch_dir(&orphan_id);
    }

    /// A reached bound stops the pass and appears in its report.
    #[tokio::test]
    async fn the_sweep_records_the_bound_that_stopped_it() {
        let _root = scratch_root("the-sweep-records-the-bo");
        let pool = sweep_pool().await;
        let runs = InMemoryAgentRunStore::new();
        let jobs = InMemoryJobStore::new();
        for _ in 0..3 {
            let session_id = create_session(&pool).await;
            let root = crate::scratch::session_scratch_dir(&session_id).expect("create the tree");
            std::fs::write(root.join("artifact.bin"), b"hello").expect("write an artifact");
            set_activity(&pool, &session_id, 30 * DAY_MS).await;
        }

        let report = sweep_scratch_once_with_budget(
            &pool,
            &runs,
            &jobs,
            policy(),
            chrono::Utc::now().timestamp_millis(),
            SweepBudget {
                max_candidates: 2,
                max_reclaims: 16,
                wall_clock_ms: 30_000,
            },
        )
        .await;

        assert_eq!(report.candidates, 2, "report: {report:?}");
        assert_eq!(report.reclaimed_idle, 2, "report: {report:?}");
        assert_eq!(
            report.stopped,
            Some(SweepStop::Candidates),
            "report: {report:?}"
        );
    }

    /// A pass that hits its reclaim bound stops and records that it stopped.
    #[tokio::test]
    async fn the_sweep_records_the_reclaim_bound_that_stopped_it() {
        let _root = scratch_root("the-sweep-records-the-re");
        let pool = sweep_pool().await;
        let runs = InMemoryAgentRunStore::new();
        let jobs = InMemoryJobStore::new();
        for _ in 0..3 {
            let session_id = create_session(&pool).await;
            let root = crate::scratch::session_scratch_dir(&session_id).expect("create the tree");
            std::fs::write(root.join("artifact.bin"), b"hello").expect("write an artifact");
            set_activity(&pool, &session_id, 30 * DAY_MS).await;
        }

        let report = sweep_scratch_once_with_budget(
            &pool,
            &runs,
            &jobs,
            policy(),
            chrono::Utc::now().timestamp_millis(),
            SweepBudget {
                max_candidates: 16,
                max_reclaims: 1,
                wall_clock_ms: 30_000,
            },
        )
        .await;

        assert_eq!(report.reclaimed_idle, 1, "report: {report:?}");
        assert_eq!(
            report.stopped,
            Some(SweepStop::Reclaims),
            "report: {report:?}"
        );
    }

    #[tokio::test]
    async fn a_disabled_policy_never_sweeps() {
        let _root = scratch_root("a-disabled-policy-never-");
        let pool = sweep_pool().await;
        let runs = InMemoryAgentRunStore::new();
        let jobs = InMemoryJobStore::new();
        let session_id = create_session(&pool).await;
        let root = crate::scratch::session_scratch_dir(&session_id).expect("create the tree");
        set_activity(&pool, &session_id, 30 * DAY_MS).await;

        let report = sweep_scratch_once(
            &pool,
            &runs,
            &jobs,
            ScratchRetentionPolicy {
                enabled: false,
                ..policy()
            },
            chrono::Utc::now().timestamp_millis(),
        )
        .await;

        assert_eq!(report.candidates, 0, "report: {report:?}");
        assert!(root.exists(), "a disabled policy reclaims nothing");
        let _ = crate::scratch::reclaim_session_scratch_dir(&session_id);
    }

    /// The operator disposition is a dry run by default: it reports and
    /// removes nothing.
    #[tokio::test]
    async fn the_operator_reclaim_is_a_dry_run_by_default() {
        let _root = scratch_root("the-operator-reclaim-is-");
        let pool = sweep_pool().await;
        let runs = InMemoryAgentRunStore::new();
        let jobs = InMemoryJobStore::new();
        let session_id = create_session(&pool).await;
        let root = crate::scratch::session_scratch_dir(&session_id).expect("create the tree");
        std::fs::write(root.join("artifact.bin"), b"hello").expect("write an artifact");
        let digest = crate::scratch::session_scratch_digest_hex(&session_id);

        let outcome = reclaim_session_scratch_for_operator(&pool, &runs, &jobs, &digest, false)
            .await
            .expect("the dry run succeeds");

        assert!(outcome.present, "outcome: {outcome:?}");
        assert!(!outcome.removed, "outcome: {outcome:?}");
        assert!(outcome.reclaimable, "outcome: {outcome:?}");
        // The tree holds the daemon's owner record and the artifact.
        assert_eq!(outcome.entry_count, 2, "outcome: {outcome:?}");
        assert_eq!(outcome.byte_count, 96, "outcome: {outcome:?}");
        assert!(root.exists(), "a dry run removes nothing");
        let _ = crate::scratch::reclaim_session_scratch_dir(&session_id);
    }

    #[tokio::test]
    async fn the_operator_reclaim_removes_the_tree_when_applied() {
        let _root = scratch_root("the-operator-reclaim-rem");
        let pool = sweep_pool().await;
        let runs = InMemoryAgentRunStore::new();
        let jobs = InMemoryJobStore::new();
        let session_id = create_session(&pool).await;
        let root = crate::scratch::session_scratch_dir(&session_id).expect("create the tree");
        std::fs::write(root.join("artifact.bin"), b"hello").expect("write an artifact");
        let digest = crate::scratch::session_scratch_digest_hex(&session_id);

        let outcome = reclaim_session_scratch_for_operator(&pool, &runs, &jobs, &digest, true)
            .await
            .expect("the reclaim succeeds");

        assert!(outcome.removed, "outcome: {outcome:?}");
        assert!(!outcome.leased, "outcome: {outcome:?}");
        assert!(!root.exists(), "the tree is removed");
    }

    /// An empty orphan without an owner record has no contents left to reclaim.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_sweep_reclaims_an_empty_orphan_with_no_owner_record() {
        let _root = scratch_root("empty-record-less-orphan");
        let pool = sweep_pool().await;
        let runs = InMemoryAgentRunStore::new();
        let jobs = InMemoryJobStore::new();
        let orphan_id = format!("orphan-{}", uuid::Uuid::new_v4());
        let root = crate::scratch::session_scratch_dir(&orphan_id).expect("create the tree");
        std::fs::remove_file(root.join(crate::scratch::OWNER_RECORD_NAME))
            .expect("drop the owner record");
        backdate_tree(&root, 48 * 60 * 60 * 1000);
        let sessions_root = root.parent().expect("the sessions root").to_path_buf();
        let digest_hex = crate::scratch::session_scratch_digest_hex(&orphan_id);

        let report = sweep_scratch_once(
            &pool,
            &runs,
            &jobs,
            policy(),
            chrono::Utc::now().timestamp_millis(),
        )
        .await;

        assert_eq!(report.failed, 0, "report: {report:?}");
        assert_eq!(report.reclaimed_orphan, 1, "report: {report:?}");
        assert!(
            tombstone_names(&sessions_root, &digest_hex).is_empty(),
            "the reclaimed tree must leave no tombstone behind"
        );
    }

    /// The operator disposition removes an empty tree whose owner record is
    /// missing: there is nothing left to dispose of.
    #[tokio::test]
    async fn the_operator_reclaim_removes_an_empty_tree_with_no_owner_record() {
        let _root = scratch_root("operator-empty-record");
        let pool = sweep_pool().await;
        let runs = InMemoryAgentRunStore::new();
        let jobs = InMemoryJobStore::new();
        let session_id = create_session(&pool).await;
        let root = crate::scratch::session_scratch_dir(&session_id).expect("create the tree");
        std::fs::remove_file(root.join(crate::scratch::OWNER_RECORD_NAME))
            .expect("drop the owner record");
        let digest = crate::scratch::session_scratch_digest_hex(&session_id);

        let outcome = reclaim_session_scratch_for_operator(&pool, &runs, &jobs, &digest, true)
            .await
            .expect("the reclaim completes");

        assert!(outcome.removed, "outcome: {outcome:?}");
        assert!(!root.exists(), "the tree is removed");
    }

    /// Operator reclamation still refuses content-bearing trees without a valid owner record.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_operator_reclaim_refuses_a_content_bearing_tree_with_no_owner_record() {
        let _root = scratch_root("operator-content-record");
        let pool = sweep_pool().await;
        let runs = InMemoryAgentRunStore::new();
        let jobs = InMemoryJobStore::new();
        let session_id = create_session(&pool).await;
        let root = crate::scratch::session_scratch_dir(&session_id).expect("create the tree");
        std::fs::remove_file(root.join(crate::scratch::OWNER_RECORD_NAME))
            .expect("drop the owner record");
        std::fs::write(root.join("artifact.bin"), b"hello").expect("write an artifact");
        let digest = crate::scratch::session_scratch_digest_hex(&session_id);

        let outcome = reclaim_session_scratch_for_operator(&pool, &runs, &jobs, &digest, true)
            .await
            .expect("the reclaim completes");

        assert!(!outcome.removed, "outcome: {outcome:?}");
        assert_eq!(
            outcome.refusal,
            Some(crate::scratch::ReclaimRefusal::OwnershipUnverifiable),
            "the operator must be told which rule refused the tree: {outcome:?}"
        );
        assert!(
            !outcome.reclaimable,
            "a tree the daemon cannot prove it owns is not reclaimable: {outcome:?}"
        );
        // The content is still there: the refusal removed nothing.
        let sessions_root = root.parent().expect("the sessions root").to_path_buf();
        let tombstone = tombstone_names(&sessions_root, &digest);
        assert_eq!(
            tombstone.len(),
            1,
            "the refused tree stays under a tombstone"
        );
        let survivor = sessions_root.join(&tombstone[0]);
        assert!(
            survivor.join("artifact.bin").exists(),
            "the refused tree's content must survive: {survivor:?}"
        );
    }

    /// The operator disposition refuses a tree that is still in use.
    #[tokio::test]
    async fn the_operator_reclaim_refuses_a_leased_tree() {
        let _root = scratch_root("the-operator-reclaim-ref");
        let pool = sweep_pool().await;
        let runs = InMemoryAgentRunStore::new();
        let jobs = InMemoryJobStore::new();
        let session_id = create_session(&pool).await;
        let root = crate::scratch::session_scratch_dir(&session_id).expect("create the tree");
        let digest = crate::scratch::session_scratch_digest_hex(&session_id);
        accept_turn(&pool, &session_id).await;

        let outcome = reclaim_session_scratch_for_operator(&pool, &runs, &jobs, &digest, true)
            .await
            .expect("the reclaim is decided");

        assert!(outcome.leased, "outcome: {outcome:?}");
        assert!(!outcome.removed, "outcome: {outcome:?}");
        assert!(root.exists(), "a leased tree is not removed");
        let _ = crate::scratch::reclaim_session_scratch_dir(&session_id);
    }

    /// A digest that names no tree is a clean no-op.
    #[tokio::test]
    async fn the_operator_reclaim_of_an_unknown_digest_is_a_clean_no_op() {
        let _root = scratch_root("the-operator-reclaim-of-");
        let pool = sweep_pool().await;
        let runs = InMemoryAgentRunStore::new();
        let jobs = InMemoryJobStore::new();
        let digest = crate::scratch::session_scratch_digest_hex("no-such-session");

        let outcome = reclaim_session_scratch_for_operator(&pool, &runs, &jobs, &digest, true)
            .await
            .expect("the reclaim is decided");

        assert!(!outcome.present, "outcome: {outcome:?}");
        assert!(!outcome.removed, "outcome: {outcome:?}");
        assert!(!outcome.leased, "outcome: {outcome:?}");
        assert_eq!(outcome.byte_count, 0, "outcome: {outcome:?}");
    }

    /// A digest is a handle, not a path. A path never reaches the filesystem.
    #[tokio::test]
    async fn the_operator_reclaim_refuses_anything_that_is_not_a_digest() {
        let _root = scratch_root("the-operator-reclaim-ref");
        let pool = sweep_pool().await;
        let runs = InMemoryAgentRunStore::new();
        let jobs = InMemoryJobStore::new();

        for candidate in [
            "/etc",
            "../../etc",
            "not-a-digest",
            &"a".repeat(63),
            &"z".repeat(64),
            // A session id is not a digest either: the mapping runs forward,
            // so the request can never name a session.
            "scratch-operator-plain-session",
        ] {
            let outcome =
                reclaim_session_scratch_for_operator(&pool, &runs, &jobs, candidate, true).await;
            assert!(
                outcome.is_err(),
                "{candidate} was accepted as a digest: {outcome:?}"
            );
        }
    }

    /// Operator removal unlinks an in-tree symlink without following its outside target.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_operator_reclaim_removes_a_linked_tree_without_touching_its_target() {
        let _root = scratch_root("the-operator-reclaim-rem");
        let pool = sweep_pool().await;
        let runs = InMemoryAgentRunStore::new();
        let jobs = InMemoryJobStore::new();
        let session_id = create_session(&pool).await;
        let root = crate::scratch::session_scratch_dir(&session_id).expect("create the tree");

        // An outside directory the tree must not be able to reach into.
        let outside = std::env::temp_dir().join(format!(
            "scratch-operator-outside-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&outside).expect("create the outside directory");
        std::fs::write(outside.join("precious.txt"), b"outside content").expect("write outside");
        std::os::unix::fs::symlink(&outside, root.join("link")).expect("plant a symlink");

        let digest = crate::scratch::session_scratch_digest_hex(&session_id);

        // The automatic path refuses the tree.
        let automatic = crate::scratch::reclaim_session_scratch_dir(&session_id);
        assert!(
            automatic.is_err(),
            "the automatic path must refuse a tree holding a symlink"
        );

        // The operator path removes it.
        let outcome = reclaim_session_scratch_for_operator(&pool, &runs, &jobs, &digest, true)
            .await
            .expect("the operator reclaim succeeds");

        assert!(outcome.removed, "outcome: {outcome:?}");
        assert!(!root.exists(), "the tree is removed");
        assert!(
            outside.join("precious.txt").exists(),
            "the operator path must not remove the symlink's target"
        );
        assert_eq!(
            std::fs::read(outside.join("precious.txt")).expect("read outside"),
            b"outside content",
            "the operator path must not modify the symlink's target"
        );
        let _ = std::fs::remove_dir_all(&outside);
    }
}
