//! One-shot commit-message generation from the staged diff.
//!
//! Mirrors the inline-editor generation path: no session turn, no tools,
//! bounded staged diff, bounded output, and a typed `Refused` outcome for
//! every failure. The `commit` built-in agent owns the default prompt and
//! optional model; panel-selected values outrank it, the caller session
//! fallback sits below it, and the daemon config default is last.

use futures_util::StreamExt;

use codegg_core::session::qualified_model::ModelAddress;
use codegg_protocol::core::{CoreResponse, ReasoningOverride};
use codegg_protocol::git::{GitCommitMessageGenerateRequestDto, GitCommitMessageOutcome};

use crate::core::daemon::CoreDaemon;
use crate::provider::wire::ReasoningControl;
use crate::provider::{ChatRequest, ContentPart, Message, Provider, ProviderRequestContext};

const MAX_OUTPUT_TOKENS: usize = 512;
const MAX_OUTPUT_BYTES: usize = 8 * 1024;
const MAX_STAGED_DIFF_BYTES: usize = 64 * 1024;
const TIMEOUT_SECS: u64 = 60;
const DEFAULT_SYSTEM_PROMPT: &str = "You write a concise Git commit message for the staged \
changes shown to you. Return only the commit message text: an imperative subject line at \
most 72 characters, then an optional short body after a blank line. No Markdown fences, no \
quotes, no explanation.";

const REFUSAL_UNAVAILABLE: &str = "commit_message_unavailable";
const REFUSAL_NO_STAGED_CHANGES: &str = "commit_message_no_staged_changes";
const REFUSAL_MODEL_UNAVAILABLE: &str = "commit_message_model_unavailable";
const REFUSAL_REASONING_NOT_ADMITTED: &str = "commit_message_reasoning_not_admitted";
const REFUSAL_PROVIDER_ERROR: &str = "commit_message_provider_error";
const REFUSAL_EMPTY_OUTPUT: &str = "commit_message_empty_output";

pub(crate) async fn handle_git_commit_message_generate(
    daemon: &CoreDaemon,
    request: GitCommitMessageGenerateRequestDto,
) -> Result<CoreResponse, crate::error::AppError> {
    let outcome = generate_commit_message(daemon, &request).await;
    Ok(CoreResponse::GitCommitMessageGenerated { outcome })
}

fn refused(code: &str) -> GitCommitMessageOutcome {
    GitCommitMessageOutcome::Refused {
        code: code.to_owned(),
    }
}

async fn generate_commit_message(
    daemon: &CoreDaemon,
    request: &GitCommitMessageGenerateRequestDto,
) -> GitCommitMessageOutcome {
    let git_root = match daemon
        .resolve_workspace_git_root(&request.project_id, &request.workspace_id)
        .await
    {
        Ok((_, git_root)) => git_root,
        Err(_) => return refused(REFUSAL_UNAVAILABLE),
    };
    let argv = vec![
        "git".to_string(),
        "diff".to_string(),
        "--staged".to_string(),
        "--no-color".to_string(),
    ];
    let diff = match crate::core::daemon_git::run_git_read_text(&argv, &git_root).await {
        Ok(diff) => diff,
        Err(_) => return refused(REFUSAL_UNAVAILABLE),
    };
    if diff.trim().is_empty() {
        return refused(REFUSAL_NO_STAGED_CHANGES);
    }
    let diff = bound_diff(&diff);

    let config = super::load_config_or_default();
    let agents =
        crate::agent::resolve_agents_with_context(&config, Some(&git_root)).unwrap_or_default();
    let commit_agent = agents
        .iter()
        .find(|agent| agent.runtime_kind == Some(crate::agent::AgentRuntimeKind::Commit));
    let agent_model = commit_agent
        .and_then(|agent| agent.model.as_deref())
        .map(str::trim)
        .filter(|model| !model.is_empty());
    let agent_reasoning = commit_agent.and_then(|agent| {
        agent
            .reasoning_effort
            .as_deref()
            .map(str::trim)
            .filter(|level| !level.is_empty())
            .map(|level| ReasoningOverride::Effort {
                level: level.to_owned(),
            })
            .or_else(|| {
                agent
                    .thinking_budget
                    .map(|tokens| ReasoningOverride::Budget { tokens })
            })
    });
    let system_prompt = commit_agent
        .and_then(|agent| agent.system_prompt.as_deref())
        .map(str::trim)
        .filter(|prompt| !prompt.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| DEFAULT_SYSTEM_PROMPT.to_owned());

    let panel_model = request
        .model
        .as_deref()
        .map(str::trim)
        .filter(|model| !model.is_empty());
    let fallback_model = request
        .fallback_model
        .as_deref()
        .map(str::trim)
        .filter(|model| !model.is_empty());
    let configured_model = config
        .model
        .as_deref()
        .map(str::trim)
        .filter(|model| !model.is_empty());
    let Some((model, reasoning)) = resolve_commit_message_model(
        panel_model,
        agent_model,
        fallback_model,
        configured_model,
        request.reasoning.as_ref(),
        agent_reasoning.as_ref(),
        request.fallback_reasoning.as_ref(),
    ) else {
        return refused(REFUSAL_MODEL_UNAVAILABLE);
    };

    let provider_key = match daemon.pool.clone() {
        Some(pool) => {
            crate::core::session_selection::pool_resolved_provider_key(&pool, &model).await
        }
        None => match ModelAddress::parse(&model) {
            Ok(address) => address.provider_key().to_string(),
            Err(_) => return refused(REFUSAL_MODEL_UNAVAILABLE),
        },
    };
    let mut registry = crate::provider::ProviderRegistry::new();
    let locators = match daemon.pool.clone() {
        Some(pool) => {
            crate::core::session_selection::pool_connection_credential_locators(&pool).await
        }
        None => Vec::new(),
    };
    crate::provider::register_builtin_with_config_connections(
        &mut registry,
        &config,
        &locators,
        None,
    );
    let provider = match registry.get(&provider_key) {
        Some(base) => base.clone_box(),
        None => return refused(REFUSAL_MODEL_UNAVAILABLE),
    };
    let reasoning = match daemon.admit_reasoning_capability(&config, &model, reasoning.as_ref()) {
        Ok(admission) => admission.selection,
        Err(_) => return refused(REFUSAL_REASONING_NOT_ADMITTED),
    };
    let model_name = match model.split_once('/') {
        Some((_, id)) => id.to_owned(),
        None => model.clone(),
    };
    let provider_context = commit_provider_context(
        request.session_id.as_deref(),
        &request.project_id,
        &request.workspace_id,
    );
    let mut chat_request = ChatRequest {
        messages: vec![Message::User {
            content: vec![ContentPart::Text {
                text: build_commit_user_prompt(&diff).into(),
            }],
        }],
        model: model_name,
        tools: None,
        system: Some(system_prompt),
        temperature: Some(0.3),
        top_p: None,
        max_tokens: Some(MAX_OUTPUT_TOKENS),
        response_format: None,
        thinking_budget: None,
        reasoning_effort: None,
        context: provider_context,
    };
    let effort = apply_reasoning_choice(&mut chat_request, reasoning);
    let collected = tokio::time::timeout(std::time::Duration::from_secs(TIMEOUT_SECS), async {
        let mut stream = match provider.stream(&chat_request).await {
            Ok(stream) => stream,
            Err(error) => {
                tracing::warn!(
                    provider_id = %provider.id(),
                    model_id = %chat_request.model,
                    error_class = error.error_class(),
                    "commit message provider stream failed"
                );
                return Err(REFUSAL_PROVIDER_ERROR);
            }
        };
        let mut generated = String::new();
        while let Some(event) = stream.next().await {
            match event {
                Ok(crate::provider::ChatEvent::TextDelta(delta)) => {
                    if generated.len().saturating_add(delta.len()) > MAX_OUTPUT_BYTES {
                        let room = MAX_OUTPUT_BYTES.saturating_sub(generated.len());
                        let cut = floor_char_boundary(&delta, room);
                        generated.push_str(&delta[..cut]);
                        break;
                    }
                    generated.push_str(&delta);
                }
                Ok(crate::provider::ChatEvent::Finish { .. }) => break,
                Ok(crate::provider::ChatEvent::Error(_error)) => {
                    tracing::warn!(
                        provider_id = %provider.id(),
                        model_id = %chat_request.model,
                        error_class = "provider_stream_event",
                        "commit message provider stream emitted an error"
                    );
                    return Err(REFUSAL_PROVIDER_ERROR);
                }
                Err(error) => {
                    tracing::warn!(
                        provider_id = %provider.id(),
                        model_id = %chat_request.model,
                        error_class = error.error_class(),
                        "commit message provider stream failed"
                    );
                    return Err(REFUSAL_PROVIDER_ERROR);
                }
                Ok(_) => {}
            }
        }
        Ok(generated)
    })
    .await;
    let generated = match collected {
        Ok(Ok(generated)) => generated,
        Ok(Err(code)) => return refused(code),
        Err(_) => return refused(REFUSAL_PROVIDER_ERROR),
    };
    let text = sanitize_commit_message(&generated);
    if text.is_empty() {
        return refused(REFUSAL_EMPTY_OUTPUT);
    }
    GitCommitMessageOutcome::Generated {
        text,
        model,
        reasoning: effort,
    }
}

/// Resolve the model and reasoning selection in the ADR-0107 order.
pub(crate) fn resolve_commit_message_model(
    panel_model: Option<&str>,
    agent_model: Option<&str>,
    fallback_model: Option<&str>,
    configured_model: Option<&str>,
    panel_reasoning: Option<&ReasoningOverride>,
    agent_reasoning: Option<&ReasoningOverride>,
    fallback_reasoning: Option<&ReasoningOverride>,
) -> Option<(String, Option<ReasoningOverride>)> {
    let clean = |model: Option<&str>| {
        model
            .map(str::trim)
            .filter(|model| !model.is_empty())
            .map(str::to_owned)
    };
    if let Some(model) = clean(panel_model) {
        return Some((model, panel_reasoning.cloned()));
    }
    if let Some(model) = clean(agent_model) {
        return Some((model, agent_reasoning.cloned()));
    }
    if let Some(model) = clean(fallback_model) {
        return Some((model, fallback_reasoning.cloned()));
    }
    clean(configured_model).map(|model| (model, None))
}

fn bound_diff(diff: &str) -> String {
    if diff.len() <= MAX_STAGED_DIFF_BYTES {
        return diff.to_owned();
    }
    let cut = floor_char_boundary(diff, MAX_STAGED_DIFF_BYTES);
    let mut bounded = String::with_capacity(cut + 64);
    bounded.push_str(&diff[..cut]);
    bounded.push_str("\n[diff truncated at 64 KiB]");
    bounded
}

fn build_commit_user_prompt(diff: &str) -> String {
    let mut prompt = String::with_capacity(diff.len() + 128);
    prompt.push_str("Write a commit message for this staged diff.\n\nDiff:\n");
    prompt.push_str(diff);
    prompt.push_str("\n\nCommit message:");
    prompt
}

fn sanitize_commit_message(raw: &str) -> String {
    let trimmed = raw.trim();
    let unfenced = trimmed
        .strip_prefix("```")
        .and_then(|rest| {
            let without_language = rest.split_once('\n').map(|(_, body)| body).unwrap_or(rest);
            without_language.strip_suffix("```").map(str::trim)
        })
        .unwrap_or(trimmed);
    unfenced.trim().to_owned()
}

fn commit_provider_context(
    session_id: Option<&str>,
    project_id: &str,
    workspace_id: &str,
) -> ProviderRequestContext {
    let session_id = session_id
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            use sha2::Digest;
            format!(
                "commit-{:x}",
                sha2::Sha256::digest(format!("{project_id}\0{workspace_id}").as_bytes())
            )
        });
    ProviderRequestContext {
        session_id: Some(session_id.into()),
        ..Default::default()
    }
}

fn apply_reasoning_choice(
    request: &mut ChatRequest,
    chosen: Option<ReasoningOverride>,
) -> Option<String> {
    match chosen? {
        ReasoningOverride::Effort { level } => {
            request.thinking_budget = None;
            request.reasoning_effort = Some(level.clone());
            request.context.reasoning = ReasoningControl::Unspecified;
            Some(level)
        }
        ReasoningOverride::Budget { tokens } => {
            request.reasoning_effort = None;
            request.thinking_budget = Some(tokens);
            request.context.reasoning = ReasoningControl::Unspecified;
            None
        }
        ReasoningOverride::Off => {
            request.reasoning_effort = None;
            request.thinking_budget = None;
            request.context.reasoning = ReasoningControl::Disabled;
            None
        }
    }
}

fn floor_char_boundary(text: &str, mut index: usize) -> usize {
    if index >= text.len() {
        return text.len();
    }
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_precedence_puts_panel_before_agent_before_fallback_before_config() {
        let panel = resolve_commit_message_model(
            Some("openai/gpt-4o"),
            Some("anthropic/claude"),
            Some("google/gemini"),
            Some("deepseek/deepseek-chat"),
            Some(&ReasoningOverride::Effort {
                level: "high".into(),
            }),
            None,
            None,
        )
        .expect("panel model");
        assert_eq!(panel.0, "openai/gpt-4o");
        assert_eq!(
            panel.1,
            Some(ReasoningOverride::Effort {
                level: "high".into()
            })
        );
        let agent = resolve_commit_message_model(
            None,
            Some("anthropic/claude"),
            Some("google/gemini"),
            Some("deepseek/deepseek-chat"),
            None,
            Some(&ReasoningOverride::Off),
            Some(&ReasoningOverride::Budget { tokens: 128 }),
        )
        .expect("agent model");
        assert_eq!(agent.0, "anthropic/claude");
        assert_eq!(agent.1, Some(ReasoningOverride::Off));
        let fallback = resolve_commit_message_model(
            None,
            None,
            Some("google/gemini"),
            Some("deepseek/deepseek-chat"),
            None,
            None,
            Some(&ReasoningOverride::Budget { tokens: 128 }),
        )
        .expect("fallback model");
        assert_eq!(fallback.0, "google/gemini");
        assert_eq!(fallback.1, Some(ReasoningOverride::Budget { tokens: 128 }));
        let configured = resolve_commit_message_model(
            None,
            None,
            None,
            Some("deepseek/deepseek-chat"),
            None,
            None,
            None,
        )
        .expect("configured model");
        assert_eq!(configured.0, "deepseek/deepseek-chat");
        assert_eq!(configured.1, None);
        assert_eq!(
            resolve_commit_message_model(None, None, None, None, None, None, None),
            None,
            "no tier names a model, so the request refuses rather than guesses"
        );
    }

    #[test]
    fn a_blank_panel_model_is_not_an_override() {
        let resolved = resolve_commit_message_model(
            Some("   "),
            Some("anthropic/claude"),
            None,
            None,
            None,
            None,
            None,
        )
        .expect("agent model");
        assert_eq!(resolved.0, "anthropic/claude");
    }

    #[test]
    fn the_staged_diff_is_bounded_on_a_character_boundary() {
        let large = format!("a{}", "é".repeat(MAX_STAGED_DIFF_BYTES));
        let bounded = bound_diff(&large);
        assert!(bounded.len() <= MAX_STAGED_DIFF_BYTES + 40);
        assert!(bounded.ends_with("[diff truncated at 64 KiB]"));
        assert!(bounded.is_char_boundary(bounded.len()));
        assert_eq!(bound_diff("small diff"), "small diff");
    }

    #[test]
    fn a_fenced_output_is_unwrapped_and_blank_output_is_empty() {
        assert_eq!(
            sanitize_commit_message("```\nfix: thing\n\nbody\n```"),
            "fix: thing\n\nbody"
        );
        assert_eq!(sanitize_commit_message("  fix: thing  "), "fix: thing");
        assert_eq!(sanitize_commit_message("   \n  "), "");
    }

    #[test]
    fn the_prompt_carries_the_staged_diff() {
        let prompt = build_commit_user_prompt("diff --git a/x b/x");
        assert!(prompt.contains("diff --git a/x b/x"));
        assert!(prompt.contains("Commit message:"));
    }
}
