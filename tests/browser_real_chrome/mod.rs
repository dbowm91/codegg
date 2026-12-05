//! Opt-in browser-runtime gate. Live acceptance requires the reviewed managed binary.

#[path = "verified_pin.inc"]
pub mod verified_pin;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::thread;
use std::time::Duration;

use codegg::tool::backend::{ToolBackendKind, ToolExecutionContext};
use codegg::tool::browser::provision::{self, BinarySource, PINNED_SHELL};
use codegg::tool::browser::tools::BrowserTool;
use codegg::tool::Tool;

#[tokio::test(flavor = "current_thread")]
async fn live_audit_returns_one_report_and_two_managed_chrome_attachments() {
    let binary = provision::resolve(None).expect("verified managed Chrome resolves");
    assert_eq!(binary.source, BinarySource::Managed);
    println!("MED-P006_CHROME_PATH={}", binary.path.display());
    println!(
        "MED-P006_CHROME_BUILD=Chrome for Testing {}",
        PINNED_SHELL.version.expect("the managed pin has a version")
    );

    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind loopback fixture server");
    listener
        .set_nonblocking(true)
        .expect("make fixture listener stoppable");
    let address = listener.local_addr().expect("fixture server address");
    let stop = Arc::new(AtomicBool::new(false));
    let server_stop = Arc::clone(&stop);
    let fixture = include_str!("../fixtures/browser-review/index.html").to_owned();
    let server = thread::spawn(move || {
        while !server_stop.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let mut request = [0_u8; 4096];
                    let count = stream.read(&mut request).unwrap_or(0);
                    let request = String::from_utf8_lossy(&request[..count]);
                    let path = request
                        .lines()
                        .next()
                        .and_then(|line| line.split_whitespace().nth(1))
                        .unwrap_or("/");
                    let (status, content_type, body) = if path == "/" {
                        ("200 OK", "text/html; charset=utf-8", fixture.as_str())
                    } else {
                        ("404 Not Found", "application/json", "{}")
                    };
                    let response = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Type: {content_type}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(response.as_bytes());
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    let session_id = "med-p006-live-audit-receipt";
    let browser = BrowserTool::new(None);
    let mut context = ToolExecutionContext::with_backend(ToolBackendKind::Native);
    context.session_id = Some(session_id.to_owned());
    let run_result = async {
        let opened = browser
            .execute_structured(
                serde_json::json!({
                    "action": "open",
                    "url": format!("http://{address}/")
                }),
                Some(context.clone()),
            )
            .await
            .map_err(|error| format!("open fixture: {error}"))?;
        if !opened.output.contains("Browser review fixture") {
            return Err(format!("fixture title was not observed: {}", opened.output));
        }
        browser
            .execute_structured(
                serde_json::json!({
                    "action": "audit",
                    "viewports": ["desktop", "mobile"]
                }),
                Some(context.clone()),
            )
            .await
            .map_err(|error| format!("audit fixture: {error}"))
    }
    .await;

    let _ = browser
        .execute_structured(serde_json::json!({"action": "close"}), Some(context))
        .await;
    stop.store(true, Ordering::SeqCst);
    server.join().expect("fixture server exits");

    let audit = run_result.expect("managed Chrome completes the live audit");
    println!("MED-P006_AUDIT_REPORT_BEGIN");
    println!("{}", audit.output);
    println!("MED-P006_AUDIT_REPORT_END");
    assert!(audit.output.contains("desktop 1280x800: pass"));
    assert!(audit.output.contains("mobile 375x812: fail"));
    assert!(audit.output.contains("offender overflow <div> right=383.0"));
    assert_eq!(audit.attachments.len(), 2);
    assert!(!audit.output.contains("screenshot withheld:"));
    for attachment in &audit.attachments {
        assert_eq!(attachment.media_type, "image/png");
        let name = attachment.name.as_deref().expect("audit attachment name");
        assert!(audit
            .output
            .contains(&format!("screenshot attachment: {name}")));
        println!(
            "MED-P006_ATTACHMENT={name} bytes={}",
            attachment.bytes.len()
        );
    }
}
