//! Local execution-node listener and stdio proxy.
//!
//! The node owns a private Unix socket, builds the real tool registry for each
//! attached workspace, and executes coordinator-authorized invocations against
//! it with bounded output, process-group cancellation, and runtime-only
//! invocation state. It holds no approval, policy, audit, session, or scheduler
//! authority; the coordinator's `ToolBroker` remains the authority boundary.
//! See `architecture/remote-workspace.md`.

use std::path::PathBuf;
use std::time::Duration;

use codegg_node_protocol::NodeError;

#[cfg(unix)]
mod unix;

/// Start the private local node listener. The socket uses a private Unix
/// directory and only accepts peers with the daemon owner's uid.
pub fn run(socket: Option<PathBuf>) -> Result<(), NodeError> {
    #[cfg(unix)]
    {
        unix::run(socket, Duration::from_secs(15 * 60))
    }
    #[cfg(not(unix))]
    {
        let _ = socket;
        Err(NodeError::new(
            codegg_node_protocol::ErrorClass::UnsupportedPlatform,
            "execution nodes require Unix sockets and a registered filesystem sandbox backend",
        ))
    }
}

/// Bridge raw stdio bytes to the node socket, starting the same installed
/// executable when no listener is present unless no_start is set.
pub async fn proxy(socket: Option<PathBuf>, no_start: bool) -> Result<(), NodeError> {
    #[cfg(unix)]
    {
        unix::proxy(socket, no_start, Duration::from_secs(10)).await
    }
    #[cfg(not(unix))]
    {
        let _ = (socket, no_start);
        Err(NodeError::new(
            codegg_node_protocol::ErrorClass::UnsupportedPlatform,
            "execution-node proxy requires Unix sockets",
        ))
    }
}

/// Resolve the default per-user node socket. The enclosing .codegg tree is
/// already a sandbox-denied root; the exact socket path is also listed for
/// policy tests and operator diagnostics.
pub fn default_socket_path() -> Result<PathBuf, NodeError> {
    let home = dirs::home_dir().ok_or_else(|| {
        NodeError::new(
            codegg_node_protocol::ErrorClass::WorkspaceUnavailable,
            "the current user's home directory could not be resolved",
        )
    })?;
    Ok(home.join(".codegg").join("node").join("node.sock"))
}
