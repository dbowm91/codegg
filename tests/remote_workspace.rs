use codegg::remote::{HostDescriptor, RemoteConnectionManager, RemoteFailureCode};

#[tokio::test]
async fn invalid_descriptor_is_rejected_before_remote_state_is_created() {
    let data = tempfile::tempdir().expect("private test data dir");
    let manager = RemoteConnectionManager::new(data.path().to_path_buf());
    let error = manager
        .probe(&HostDescriptor::new("-oProxyCommand=evil"), ".", false)
        .await
        .expect_err("option-like host must be refused");
    assert_eq!(error.code, RemoteFailureCode::InvalidHost);
    assert!(
        !data.path().join("remote").exists(),
        "invalid host must not create SSH state"
    );
}

#[test]
fn taxonomy_and_probe_parser_are_publicly_checkable() {
    use codegg::remote::parse_facts;
    assert_eq!(
        RemoteFailureCode::UnknownHostKey.as_str(),
        "unknown_host_key"
    );
    let error = parse_facts(b"os=Linux\n").expect_err("incomplete facts are refused");
    assert_eq!(error.code, RemoteFailureCode::ProbeIncomplete);
}
