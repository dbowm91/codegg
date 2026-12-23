#![allow(dead_code)]

use codegg::core::daemon::CoreDaemon;

pub async fn record(
    daemon: &CoreDaemon,
    root: &std::path::Path,
    state: codegg_core::AgentTrustState,
) {
    let canonical = std::fs::canonicalize(root).expect("canonical launch directory");
    codegg_core::ProjectAgentTrustStore::new(daemon.pool.clone().expect("daemon pool"))
        .record(&canonical.to_string_lossy(), None, state)
        .await
        .expect("record the agent trust decision");
}

pub async fn allow_agents(daemon: &CoreDaemon, root: &std::path::Path) {
    record(daemon, root, codegg_core::AgentTrustState::Allowed).await;
}

pub async fn deny_agents(daemon: &CoreDaemon, root: &std::path::Path) {
    record(daemon, root, codegg_core::AgentTrustState::Denied).await;
}
