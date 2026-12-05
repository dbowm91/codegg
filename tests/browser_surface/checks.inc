use codegg::config::schema::{BrowserConfig, BrowserEgressConfig, Config};
use codegg::tool::backend::ToolExecutionContext;
use codegg::tool::{ToolBackendKind, ToolCategory, ToolRegistry};
use serde_json::json;

#[test]
fn registered_browser_tools_keep_the_declared_authority_split() {
    let registry = ToolRegistry::with_defaults();
    let browser = registry.get("browser").expect("browser registered");
    let browser_act = registry.get("browser_act").expect("browser_act registered");

    assert_eq!(browser.category(), ToolCategory::ReadOnly);
    assert_eq!(browser_act.category(), ToolCategory::Mutating);
    let browser_schema = browser.parameters();
    let read_actions = browser_schema["properties"]["action"]["enum"]
        .as_array()
        .expect("browser actions");
    let browser_act_schema = browser_act.parameters();
    let act_actions = browser_act_schema["properties"]["action"]["enum"]
        .as_array()
        .expect("browser_act actions");
    assert!(read_actions.iter().any(|action| action == "screenshot"));
    assert!(act_actions.iter().any(|action| action == "upload"));
}

#[tokio::test(flavor = "current_thread")]
async fn config_registry_threads_local_only_policy_before_browser_start() {
    let config = Config {
        browser: Some(BrowserConfig {
            egress: Some(BrowserEgressConfig::LocalOnly),
            allow_hosts: Some(vec!["allowed.example".to_owned()]),
            ..BrowserConfig::default()
        }),
        ..Config::default()
    };
    let registry = ToolRegistry::with_config(&config);
    let mut context = ToolExecutionContext::with_backend(ToolBackendKind::Native);
    context.session_id = Some("browser-surface-config".to_owned());
    let error = registry
        .get("browser")
        .expect("browser registered from config")
        .execute_structured(
            json!({"action":"open","url":"https://blocked.example"}),
            Some(context),
        )
        .await
        .expect_err("non-allowlisted URL must fail before launch")
        .to_string();

    assert!(error.contains("blocked.example"));
    assert!(error.contains("local_only"));
}

#[test]
fn browser_capabilities_are_process_denied_in_shared_checkouts() {
    use codegg::tool::process_capability::{
        process_capability, shared_profile_denied_tools, ToolProcessCapability,
    };
    use codegg_core::process_admission::ProcessKind;

    assert_eq!(
        process_capability("browser"),
        ToolProcessCapability::Spawns(ProcessKind::ManagedProcess)
    );
    assert_eq!(
        process_capability("browser_act"),
        ToolProcessCapability::Spawns(ProcessKind::ManagedProcess)
    );
    let denied = shared_profile_denied_tools(&[]);
    assert!(denied.iter().any(|name| name == "browser"));
    assert!(denied.iter().any(|name| name == "browser_act"));
}
