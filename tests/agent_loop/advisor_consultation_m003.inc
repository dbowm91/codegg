//! Verify repeated, changing advisor results do not trigger recovery nudges.

use super::agent_loop_harness::build_test_agent_loop_with_pool_and_config;
use super::common::scripted_provider::ScriptedProvider;
use codegg::config::schema::{AdvisorConfig, Config};
use codegg::provider::{
    ChatEvent, ChatRequest, ContentPart, Message, ProviderRegistry, TokenUsage, ToolCall,
};
use std::sync::Arc;

#[tokio::test]
async fn four_changed_advisor_results_do_not_inject_recovery_text() {
    let advice = [
        "Use the narrow helper for the first change.",
        "Verify the ownership boundary before editing.",
        "Check the smallest affected test target.",
        "Leave unrelated in-flight files untouched.",
    ];
    let advisor_provider = ScriptedProvider::new(
        advice
            .iter()
            .map(|text| {
                vec![
                    ChatEvent::TextDelta((*text).to_owned().into()),
                    ChatEvent::Finish {
                        stop_reason: "stop".to_owned().into(),
                        usage: TokenUsage::default(),
                    },
                ]
            })
            .collect(),
    );

    let mut turn_responses: Vec<Vec<ChatEvent>> = (1..=4)
        .map(|index| {
            vec![
                ChatEvent::ToolCall(ToolCall {
                    id: format!("advisor-{index}").into(),
                    name: "advisor".to_owned().into(),
                    arguments: serde_json::json!({}),
                }),
                ChatEvent::Finish {
                    stop_reason: "tool_calls".to_owned().into(),
                    usage: TokenUsage::default(),
                },
            ]
        })
        .collect();
    turn_responses.push(vec![
        ChatEvent::TextDelta("consultations complete".to_owned().into()),
        ChatEvent::Finish {
            stop_reason: "stop".to_owned().into(),
            usage: TokenUsage::default(),
        },
    ]);
    let turn_provider = ScriptedProvider::new(turn_responses);

    let config = Config {
        advisor: Some(AdvisorConfig {
            model: Some("scripted/test/model".to_owned()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let workspace = tempfile::tempdir().expect("advisor test workspace");
    let execution = codegg_core::workspace::ExecutionContext::new(
        Arc::new(codegg_core::workspace::WorkspaceRecord {
            id: codegg_core::workspace::WorkspaceId::new(),
            canonical_root: workspace.path().to_path_buf(),
            target: Default::default(),
            display_name: "advisor-consultation-test".to_owned(),
            created_at: chrono::Utc::now(),
            last_opened_at: chrono::Utc::now(),
            archived_at: None,
        }),
        Some("advisor-consultation-session".to_owned()),
        Default::default(),
    );
    let (tool_registry, _) = codegg::tool::factory::build_session_tool_registry(
        &config,
        None,
        "advisor-consultation-session",
        None,
        codegg::model_profile::types::TaskStatePolicy::explicit_todo(),
        None,
        execution,
        Default::default(),
    );
    assert!(
        tool_registry.get("advisor").is_some(),
        "session registry includes the advisor tool"
    );
    let mut agent_loop = build_test_agent_loop_with_pool_and_config(
        Box::new(turn_provider.clone()),
        tool_registry,
        None,
        config,
    )
    .await;
    let mut provider_registry = ProviderRegistry::new();
    provider_registry.register(advisor_provider.clone());
    agent_loop.set_provider_registry(Arc::new(provider_registry));
    agent_loop
        .run(ChatRequest {
            messages: vec![Message::User {
                content: vec![ContentPart::Text {
                    text: "Consult four times before finishing.".to_owned().into(),
                }],
            }],
            model: "test/model".to_owned(),
            tools: None,
            system: None,
            temperature: None,
            top_p: None,
            max_tokens: None,
            response_format: None,
            thinking_budget: None,
            reasoning_effort: None,
            context: Default::default(),
        })
        .await
        .expect("four advisor consultations complete in one turn");

    let turn_requests = turn_provider.get_requests().await;
    let after_fourth_result = turn_requests
        .get(4)
        .expect("the provider request after the fourth advisor call is recorded");
    for (index, expected_advice) in advice.iter().enumerate() {
        let expected_id = format!("advisor-{}", index + 1);
        assert!(
            after_fourth_result.messages.iter().any(|message| matches!(
                message,
                Message::Tool { tool_call_id, content }
                    if tool_call_id.as_str() == expected_id && content.contains(expected_advice)
            )),
            "advisor result {} is present after the fourth call",
            index + 1
        );
    }

    let begins_with_recovery = |message: &Message| match message {
        Message::System { content } | Message::Tool { content, .. } => {
            content.starts_with("Recovery ")
        }
        Message::User { content } | Message::Assistant { content, .. } => {
            content.iter().any(|part| {
                matches!(
                    part,
                    ContentPart::Text { text } if text.starts_with("Recovery ")
                )
            })
        }
    };
    assert!(
        !after_fourth_result
            .messages
            .iter()
            .any(begins_with_recovery),
        "the request after the fourth advisor result has no Recovery text"
    );

    let advisor_requests = advisor_provider.get_requests().await;
    assert_eq!(
        advisor_requests.len(),
        4,
        "the advisor provider handled all four consultations"
    );
}
