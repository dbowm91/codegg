#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde_json::{json, Value};
use tempfile::tempdir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::time::timeout;

struct Proxy {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Proxy {
    async fn spawn(socket: &Path, home: &Path, no_start: bool) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_codegg"));
        command
            .arg("node")
            .arg("--proxy")
            .arg("--socket")
            .arg(socket)
            .env_clear()
            .env("HOME", home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        if no_start {
            command.arg("--no-start");
        }
        let mut child = command.spawn().expect("spawn node proxy");
        let stdin = child.stdin.take().expect("proxy stdin");
        let stdout = BufReader::new(child.stdout.take().expect("proxy stdout"));
        Self {
            child,
            stdin,
            stdout,
        }
    }

    async fn request(&mut self, request: Value) -> Value {
        let mut bytes = serde_json::to_vec(&request).expect("encode request");
        bytes.push(b'\n');
        self.stdin
            .write_all(&bytes)
            .await
            .expect("write proxy request");
        self.stdin.flush().await.expect("flush proxy request");
        let mut line = String::new();
        let read = timeout(Duration::from_secs(8), self.stdout.read_line(&mut line))
            .await
            .expect("proxy response deadline")
            .expect("read proxy response");
        assert!(read > 0, "proxy closed before a complete response");
        let response: Value = serde_json::from_str(&line).expect("JSON-RPC response");
        if std::env::var_os("CODEGG_NODE_TEST_TRANSCRIPT").is_some() {
            eprintln!("node transcript: {request} => {response}");
        }
        response
    }

    async fn kill(&mut self) {
        let _ = self.child.start_kill();
        let _ = timeout(Duration::from_secs(3), self.child.wait()).await;
    }
}

fn spawn_daemon(socket: &Path, home: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_codegg"))
        .arg("node")
        .arg("--run")
        .arg("--socket")
        .arg(socket)
        .env_clear()
        .env("HOME", home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn node daemon")
}

async fn wait_for_socket(socket: &Path) {
    timeout(Duration::from_secs(10), async {
        while !socket.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("node socket startup deadline");
}

impl Drop for Proxy {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

fn initialize(id: u64) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "initialize",
        "params": { "apiVersion": 1, "buildId": "integration-test", "capabilities": ["lifecycle"] }
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn proxy_auto_start_private_node_runs_lifecycle_and_survives_proxy_death() {
    let home = tempdir().expect("private test home");
    let node_dir = home.path().join("node");
    std::fs::create_dir(&node_dir).expect("node directory");
    std::fs::set_permissions(&node_dir, std::fs::Permissions::from_mode(0o700))
        .expect("private node directory mode");
    let socket = node_dir.join("node.sock");

    let mut refused = Proxy::spawn(&socket, home.path(), true).await;
    refused.stdin.shutdown().await.expect("close proxy input");
    let status = timeout(Duration::from_secs(10), refused.child.wait())
        .await
        .expect("--no-start refusal deadline")
        .expect("--no-start process status");
    assert!(
        !status.success(),
        "--no-start must refuse when the socket is absent"
    );
    drop(refused);
    assert!(!socket.exists(), "--no-start must not create a node");

    let mut first = Proxy::spawn(&socket, home.path(), false).await;
    let init = first.request(initialize(1)).await;
    assert_eq!(init["result"]["apiVersion"], 1);
    assert_eq!(init["result"]["capabilities"], json!(["lifecycle"]));
    assert_eq!(
        std::fs::metadata(&node_dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        std::fs::symlink_metadata(&socket)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );

    let mut second = Proxy::spawn(&socket, home.path(), true).await;
    let second_init = second.request(initialize(2)).await;
    assert_eq!(second_init["result"]["apiVersion"], 1);
    let health = second
        .request(json!({ "jsonrpc": "2.0", "id": 3, "method": "health", "params": null }))
        .await;
    assert_eq!(health["result"]["healthy"], true);

    first.kill().await;
    drop(first);
    let health_after_proxy_death = second
        .request(json!({ "jsonrpc": "2.0", "id": 4, "method": "health", "params": null }))
        .await;
    assert_eq!(health_after_proxy_death["result"]["healthy"], true);

    let third = Proxy::spawn(&socket, home.path(), true).await;
    let mut third = third;
    let third_init = third.request(initialize(5)).await;
    assert_eq!(third_init["result"]["apiVersion"], 1);
    let third_health = third
        .request(json!({ "jsonrpc": "2.0", "id": 6, "method": "health", "params": null }))
        .await;
    assert_eq!(third_health["result"]["healthy"], true);
    third.kill().await;
    drop(third);

    let workspace = home.path().join("workspace");
    std::fs::create_dir(&workspace).expect("workspace");
    let attach = second
        .request(json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "attach",
            "params": { "root": workspace.to_string_lossy(), "requestedIsolation": "read_only" }
        }))
        .await;
    assert_eq!(
        attach["result"]["canonicalRoot"],
        workspace.canonicalize().unwrap().to_string_lossy().as_ref()
    );
    assert!(attach["result"]["toolCount"].as_u64().unwrap_or_default() > 0);
    assert_eq!(attach["result"]["requestedIsolation"], "read_only");
    assert!(attach["result"]["obtainedIsolation"]["backend"]
        .as_str()
        .is_some());
    assert!(
        !workspace.join(".codegg/runs").exists(),
        "the registry RunStore must remain under node scratch"
    );
    let scratch = node_dir.join("scratch");
    assert!(scratch.is_dir(), "the node-local scratch root must exist");
    assert_eq!(
        std::fs::metadata(&scratch).unwrap().permissions().mode() & 0o777,
        0o700
    );
    if std::env::var_os("CODEGG_NODE_TEST_TRANSCRIPT").is_some() {
        eprintln!(
            "node runtime evidence: tool_count={} requested_isolation={} obtained={} scratch={} directory_mode=0700 socket_mode=0600",
            attach["result"]["toolCount"],
            attach["result"]["requestedIsolation"],
            attach["result"]["obtainedIsolation"],
            scratch.display()
        );
    }
    let canonical_root = attach["result"]["canonicalRoot"].as_str().unwrap();

    let detached = second
        .request(json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "detach",
            "params": { "root": canonical_root }
        }))
        .await;
    assert_eq!(detached["result"]["detached"], true);

    let attached_again = second
        .request(json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "attach",
            "params": { "root": workspace.to_string_lossy(), "requestedIsolation": "read_only" }
        }))
        .await;
    assert_eq!(attached_again["result"]["canonicalRoot"], canonical_root);
    let detached_again = second
        .request(json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "detach",
            "params": { "root": canonical_root }
        }))
        .await;
    assert_eq!(detached_again["result"]["detached"], true);
    let empty_health = second
        .request(json!({ "jsonrpc": "2.0", "id": 12, "method": "health", "params": null }))
        .await;
    assert_eq!(empty_health["result"]["attachedWorkspaces"], 0);

    let shutdown = second
        .request(json!({ "jsonrpc": "2.0", "id": 13, "method": "shutdown", "params": null }))
        .await;
    assert_eq!(shutdown["result"]["shuttingDown"], true);
    let mut trailing_output = String::new();
    let trailing_bytes = timeout(
        Duration::from_secs(5),
        second.stdout.read_line(&mut trailing_output),
    )
    .await
    .expect("proxy stdout EOF after graceful node shutdown")
    .expect("read proxy stdout after shutdown");
    assert_eq!(
        trailing_bytes, 0,
        "proxy must not emit data after shutdown response"
    );
    let status = timeout(Duration::from_secs(5), second.child.wait())
        .await
        .expect("proxy should close after graceful node shutdown")
        .expect("proxy child status");
    assert!(status.success());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn proxy_recovers_stale_socket_after_daemon_crash() {
    let home = tempdir().expect("private test home");
    let node_dir = home.path().join("node");
    std::fs::create_dir(&node_dir).expect("node directory");
    std::fs::set_permissions(&node_dir, std::fs::Permissions::from_mode(0o700))
        .expect("private node directory mode");
    let socket = node_dir.join("node.sock");

    let mut daemon = spawn_daemon(&socket, home.path());
    wait_for_socket(&socket).await;
    let mut attached_proxy = Proxy::spawn(&socket, home.path(), true).await;
    let init = attached_proxy.request(initialize(1)).await;
    assert_eq!(init["result"]["apiVersion"], 1);

    daemon.start_kill().expect("kill node daemon");
    let daemon_status = timeout(Duration::from_secs(3), daemon.wait())
        .await
        .expect("crashed daemon exit deadline")
        .expect("crashed daemon status");
    assert!(!daemon_status.success());
    assert!(socket.exists(), "SIGKILL should leave a stale socket path");

    let mut trailing = String::new();
    let bytes = timeout(
        Duration::from_secs(5),
        attached_proxy.stdout.read_line(&mut trailing),
    )
    .await
    .expect("proxy observes daemon death promptly")
    .expect("read proxy output after daemon death");
    assert_eq!(bytes, 0, "proxy must close when its daemon dies");
    let proxy_status = timeout(Duration::from_secs(5), attached_proxy.child.wait())
        .await
        .expect("proxy exits after daemon death")
        .expect("proxy status after daemon death");
    assert!(proxy_status.success());
    drop(attached_proxy);

    let mut recovered = Proxy::spawn(&socket, home.path(), false).await;
    let recovered_init = recovered.request(initialize(2)).await;
    assert_eq!(recovered_init["result"]["apiVersion"], 1);
    let shutdown = recovered
        .request(json!({ "jsonrpc": "2.0", "id": 3, "method": "shutdown", "params": null }))
        .await;
    assert_eq!(shutdown["result"]["shuttingDown"], true);
    let mut trailing = String::new();
    let bytes = timeout(
        Duration::from_secs(5),
        recovered.stdout.read_line(&mut trailing),
    )
    .await
    .expect("recovered proxy shutdown EOF")
    .expect("read recovered proxy EOF");
    assert_eq!(bytes, 0);
    let status = timeout(Duration::from_secs(5), recovered.child.wait())
        .await
        .expect("recovered proxy exits")
        .expect("recovered proxy status");
    assert!(status.success());
}
