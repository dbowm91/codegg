use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot, Mutex};

use super::DebugError;

pub(crate) const MAX_DAP_FRAME_BYTES: usize = 4 * 1024 * 1024;
const MAX_DAP_HEADER_BYTES: usize = 8192;
const MAX_DAP_PENDING_REQUESTS: usize = 64;
const DAP_EVENT_QUEUE_CAPACITY: usize = 16;

pub(crate) struct DapClient {
    next_seq: AtomicI64,
    stdin: Mutex<tokio::process::ChildStdin>,
    pending: Arc<Mutex<HashMap<i64, oneshot::Sender<Result<Value, DebugError>>>>>,
}

impl DapClient {
    pub(crate) fn new(
        stdin: tokio::process::ChildStdin,
        stdout: tokio::process::ChildStdout,
    ) -> (Arc<Self>, mpsc::Receiver<Value>) {
        let pending = Arc::new(Mutex::new(HashMap::new()));
        let (events_tx, events_rx) = mpsc::channel(DAP_EVENT_QUEUE_CAPACITY);
        let client = Arc::new(Self {
            next_seq: AtomicI64::new(1),
            stdin: Mutex::new(stdin),
            pending: pending.clone(),
        });
        tokio::spawn(read_loop(BufReader::new(stdout), pending, events_tx));
        (client, events_rx)
    }

    pub(crate) async fn request(
        &self,
        command: &str,
        arguments: Value,
        timeout: Duration,
    ) -> Result<Value, DebugError> {
        let seq = self.next_seq.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        let packet = serde_json::json!({"seq": seq, "type": "request", "command": command, "arguments": arguments});
        let payload = serde_json::to_vec(&packet)
            .map_err(|_| DebugError::new("debug_dap_error", "DAP request could not be encoded"))?;
        if payload.len() > MAX_DAP_FRAME_BYTES {
            return Err(DebugError::new(
                "debug_dap_frame_too_large",
                "DAP request exceeds the frame limit",
            ));
        }
        {
            let mut pending = self.pending.lock().await;
            if pending.len() >= MAX_DAP_PENDING_REQUESTS {
                return Err(DebugError::new(
                    "debug_dap_capacity_exhausted",
                    "too many DAP requests are pending",
                ));
            }
            pending.insert(seq, tx);
        }
        let result = tokio::time::timeout(timeout, async {
            let mut stdin = self.stdin.lock().await;
            let header = format!("Content-Length: {}\r\n\r\n", payload.len());
            if stdin.write_all(header.as_bytes()).await.is_err()
                || stdin.write_all(&payload).await.is_err()
                || stdin.flush().await.is_err()
            {
                return Err(DebugError::new(
                    "debug_adapter_exited",
                    "debug adapter connection closed",
                ));
            }
            drop(stdin);
            rx.await.map_err(|_| {
                DebugError::new("debug_adapter_exited", "debug adapter connection closed")
            })?
        })
        .await;
        match result {
            Ok(result) => result,
            Err(_) => {
                self.pending.lock().await.remove(&seq);
                Err(DebugError::new(
                    "debug_dap_timeout",
                    "debug adapter request timed out",
                ))
            }
        }
    }
}

async fn read_loop(
    mut reader: BufReader<tokio::process::ChildStdout>,
    pending: Arc<Mutex<HashMap<i64, oneshot::Sender<Result<Value, DebugError>>>>>,
    events: mpsc::Sender<Value>,
) {
    loop {
        let packet = match read_packet(&mut reader).await {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(error) => {
                fail_pending(&pending, error).await;
                return;
            }
        };
        match packet.get("type").and_then(Value::as_str) {
            Some("response") => {
                let Some(seq) = packet.get("request_seq").and_then(Value::as_i64) else {
                    continue;
                };
                if let Some(tx) = pending.lock().await.remove(&seq) {
                    let result = if packet
                        .get("success")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                    {
                        Ok(packet.get("body").cloned().unwrap_or(Value::Null))
                    } else {
                        let message = packet
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("debug adapter rejected the request");
                        Err(DebugError::new(
                            "debug_dap_error",
                            bounded_message(message, 512),
                        ))
                    };
                    let _ = tx.send(result);
                }
            }
            Some("event") => {
                let _ = events.send(packet).await;
            }
            _ => {}
        }
    }
    fail_pending(
        &pending,
        DebugError::new("debug_adapter_exited", "debug adapter connection closed"),
    )
    .await;
}

async fn fail_pending(
    pending: &Mutex<HashMap<i64, oneshot::Sender<Result<Value, DebugError>>>>,
    error: DebugError,
) {
    let drained = std::mem::take(&mut *pending.lock().await);
    for (_, tx) in drained {
        let _ = tx.send(Err(error.clone()));
    }
}

async fn read_packet(
    reader: &mut BufReader<tokio::process::ChildStdout>,
) -> Result<Option<Value>, DebugError> {
    let mut length = None;
    let mut total = 0usize;
    loop {
        let mut line = Vec::new();
        loop {
            let byte = match reader.read_u8().await {
                Ok(byte) => byte,
                Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof && total == 0 => {
                    return Ok(None)
                }
                Err(_) => {
                    return Err(DebugError::new(
                        "debug_adapter_exited",
                        "debug adapter connection closed",
                    ))
                }
            };
            total = total.saturating_add(1);
            if total > MAX_DAP_HEADER_BYTES {
                return Err(DebugError::new(
                    "debug_dap_frame_too_large",
                    "DAP header exceeds the frame limit",
                ));
            }
            if byte == b'\n' {
                break;
            }
            line.push(byte);
        }
        if line.is_empty() || line == b"\r" {
            break;
        }
        let text = std::str::from_utf8(&line)
            .map_err(|_| DebugError::new("debug_dap_invalid_frame", "DAP header is invalid"))?;
        if let Some((key, value)) = text.trim().split_once(':') {
            if key.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse::<usize>().ok();
            }
        }
    }
    let length = length.ok_or_else(|| {
        DebugError::new("debug_dap_invalid_frame", "DAP frame has no content length")
    })?;
    if length > MAX_DAP_FRAME_BYTES {
        return Err(DebugError::new(
            "debug_dap_frame_too_large",
            "DAP frame exceeds the frame limit",
        ));
    }
    let mut bytes = vec![0; length];
    reader
        .read_exact(&mut bytes)
        .await
        .map_err(|_| DebugError::new("debug_adapter_exited", "debug adapter connection closed"))?;
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| DebugError::new("debug_dap_invalid_frame", "DAP message is invalid JSON"))
}

pub(crate) fn bounded_message(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_owned();
    }
    let mut end = max_bytes;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;

    const FAKE_ADAPTER_PATH: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/core/tests/fake_dap_adapter.py"
    );

    #[tokio::test]
    async fn blocked_dap_write_times_out_and_releases_stdin_lock() {
        // execution-ownership: test_only
        let mut child = tokio::process::Command::new("python3")
            .args(["-u", FAKE_ADAPTER_PATH, "no-read"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("start non-reading fake adapter");
        let (client, _events) = DapClient::new(
            child.stdin.take().expect("adapter stdin"),
            child.stdout.take().expect("adapter stdout"),
        );
        let result = client
            .request(
                "large-request",
                serde_json::json!({
                    "payload": "x".repeat(MAX_DAP_FRAME_BYTES - 2048)
                }),
                Duration::from_millis(100),
            )
            .await;
        assert!(matches!(
            result,
            Err(DebugError { ref code, .. }) if code == "debug_dap_timeout"
        ));
        assert!(
            client.stdin.try_lock().is_ok(),
            "timed-out write must release stdin lock"
        );

        child.kill().await.expect("kill fake adapter");
        let _ = child.wait().await;
    }
}
