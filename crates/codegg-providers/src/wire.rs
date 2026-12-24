//! CodeGG semantic bridge to the pinned `eggpool-wire` sans-I/O kernel.

use eggpool_wire::{
    encode_request_for_surface,
    ir::{
        CanonicalBlockKind, CanonicalContentBlock, CanonicalEvent, CanonicalEventType,
        CanonicalMessage, CanonicalRequest, CanonicalRole, CanonicalTool, CanonicalToolChoice,
        MediaSource, ReasoningMode, RequestPresence, ToolChoiceMode,
    },
    profile::WireSurface,
    CanonicalToolCallAccumulator, RequestEncodeOptions,
};
use futures_util::{stream::unfold, Stream, StreamExt};
use serde_json::{Map, Value};
use std::{
    collections::{BTreeSet, VecDeque},
    fmt::Display,
};

use crate::openai_compatible::ToolChoice;
use crate::{
    ChatEvent, ChatRequest, ContentPart, Message, ProviderError, ProviderPromptCacheHints,
    ResponseFormat, TokenUsage, ToolCall,
};

/// The explicit reasoning vocabulary this bridge projects onto the kernel's
/// canonical [`eggpool_wire::ir::ReasoningIntent`].
///
/// Re-exported here because the wire module owns the mapping: the type
/// physically lives with the request types in `provider_core.rs`, and this
/// is its public path.
pub use crate::provider_core::ReasoningControl;

/// Project a CodeGG request into canonical wire semantics. Provider-private
/// reasoning is omitted: callers must opt in through a later resolved policy
/// projection before it can be represented here.
pub fn canonical_request(
    request: &ChatRequest,
    tool_choice: Option<&ToolChoice>,
) -> CanonicalRequest {
    let messages = crate::project_tool_call_history(&request.messages)
        .iter()
        .map(|message| {
            canonical_message(
                message,
                request
                    .context
                    .wire_policy
                    .as_deref()
                    .is_some_and(|policy| policy.allow_private_reasoning_round_trip),
            )
        })
        .collect();
    let mut canonical = CanonicalRequest::from_canonical(&request.model, messages);
    canonical.stream = true;
    canonical.max_output_tokens = request.max_tokens.map(|value| value as u64);
    canonical.temperature = request.temperature;
    canonical.top_p = request.top_p;
    canonical.tools = request
        .tools
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|tool| CanonicalTool {
            kind: eggpool_wire::ir::CanonicalToolKind::Function,
            name: tool.name.clone(),
            description: Some(tool.description.clone()),
            parameters: tool.parameters.as_object().cloned().unwrap_or_default(),
            cache_control: None,
            defer_loading: tool.defer_loading,
        })
        .collect();
    canonical.tool_choice = request
        .context
        .wire_policy
        .as_deref()
        .and_then(|policy| policy.tool_choice.as_deref())
        .and_then(|choice| match choice {
            "auto" => Some(CanonicalToolChoice {
                mode: ToolChoiceMode::Auto,
                function_name: None,
            }),
            "required" => Some(CanonicalToolChoice {
                mode: ToolChoiceMode::Required,
                function_name: None,
            }),
            "none" => Some(CanonicalToolChoice {
                mode: ToolChoiceMode::None,
                function_name: None,
            }),
            _ => None,
        })
        .or_else(|| {
            tool_choice.map(|choice| match choice {
                ToolChoice::Auto => CanonicalToolChoice {
                    mode: ToolChoiceMode::Auto,
                    function_name: None,
                },
                ToolChoice::Required => CanonicalToolChoice {
                    mode: ToolChoiceMode::Required,
                    function_name: None,
                },
                ToolChoice::None => CanonicalToolChoice {
                    mode: ToolChoiceMode::None,
                    function_name: None,
                },
                ToolChoice::Specific(name) => CanonicalToolChoice {
                    mode: ToolChoiceMode::Function,
                    function_name: Some(name.clone()),
                },
            })
        });
    canonical.parallel_tool_calls = request
        .context
        .wire_policy
        .as_deref()
        .and_then(|policy| policy.max_parallel_tools)
        .map(|max| max != 1);
    canonical.reasoning = reasoning_intent(request);
    canonical.response_format = request.response_format.as_ref().map(response_format);
    canonical.presence = RequestPresence {
        stream: eggpool_wire::ir::Presence::Value(true),
        max_output_tokens: presence(request.max_tokens.map(|v| v as u64)),
        temperature: presence(request.temperature),
        top_p: presence(request.top_p),
        stop: eggpool_wire::ir::Presence::Missing,
        response_format: presence(canonical.response_format.clone()),
        parallel_tool_calls: presence(canonical.parallel_tool_calls),
    };
    if let Some(policy) = request.context.wire_policy.as_deref() {
        apply_prompt_cache_hints(
            &mut canonical,
            &policy.prompt_cache,
            request.system.as_deref(),
        );
    }
    canonical
}

const MAX_CANONICAL_PROMPT_CACHE_BREAKPOINTS: usize = 4;

fn apply_prompt_cache_hints(
    request: &mut CanonicalRequest,
    hints: &ProviderPromptCacheHints,
    system: Option<&str>,
) {
    if hints.mode != crate::provider_core::PromptCacheMode::ExplicitBreakpoints {
        return;
    }

    let mut remaining = hints
        .max_breakpoints
        .min(MAX_CANONICAL_PROMPT_CACHE_BREAKPOINTS);
    if let Some(tool) = request.tools.last_mut().filter(|_| remaining > 0) {
        tool.cache_control = Some(serde_json::json!({"type":"ephemeral"}));
        remaining -= 1;
    }
    if hints.system_breakpoint && remaining > 0 {
        if !request
            .messages
            .iter()
            .any(|message| message.role == CanonicalRole::System)
        {
            if let Some(system) = system.filter(|system| !system.trim().is_empty()) {
                request.messages.insert(
                    0,
                    canonical_message(
                        &Message::System {
                            content: std::sync::Arc::new(system.to_owned()),
                        },
                        false,
                    ),
                );
            }
        }
        if let Some(block) = request
            .messages
            .iter_mut()
            .find(|message| message.role == CanonicalRole::System)
            .and_then(|message| {
                message
                    .content
                    .iter_mut()
                    .rev()
                    .find(|block| block.kind == CanonicalBlockKind::Text)
            })
        {
            block.prompt_cache_breakpoint = Some(serde_json::json!({"mode":"explicit"}));
        }
    }
}

/// Project CodeGG's reasoning intent onto the kernel's canonical intent.
///
/// The projection is lossless over the vocabulary CodeGG owns:
///
/// | CodeGG request                              | canonical `ReasoningIntent`                       |
/// |---------------------------------------------|---------------------------------------------------|
/// | no preference                               | the kernel's unspecified intent (`requested: None`)|
/// | explicit disable (`ReasoningControl::Disabled`) | the kernel's own `ReasoningIntent::disabled()` |
/// | effort label (`ChatRequest::reasoning_effort`)  | mode `Effort`, label carried verbatim         |
/// | fixed budget (`ChatRequest::thinking_budget`)    | mode `FixedBudget`, budget carried verbatim   |
/// | thinking on, no depth (`ReasoningControl::Enabled`) | mode `Adaptive`                          |
///
/// Two properties are load-bearing:
///
/// - The explicit disable is the **kernel's own constructor**, not a
///   hand-rolled literal. `ReasoningIntent::disabled()` is the only place
///   that sets `explicit_disable: true`, and the explicit-disable and the
///   no-preference intents therefore differ on the wire instead of
///   collapsing into one shape.
/// - `explicit_disable` is never written as a literal anywhere in this
///   bridge. Every other case inherits the kernel default, so a hard-coded
///   `explicit_disable: false` — the shape that made "off" unreachable —
///   cannot reappear at a construction site. `scripts/
///   check_reasoning_intent_fidelity.py` enforces this.
///
/// Effort and budget stay mutually exclusive, exactly as the agent layer
/// guarantees: the budget branch wins when both are somehow present, and
/// neither is ever converted into the other.
pub(crate) fn reasoning_intent(request: &ChatRequest) -> eggpool_wire::ir::ReasoningIntent {
    match request.context.reasoning {
        ReasoningControl::Disabled => eggpool_wire::ir::ReasoningIntent::disabled(),
        ReasoningControl::Enabled => eggpool_wire::ir::ReasoningIntent {
            requested: Some(true),
            mode: ReasoningMode::Adaptive,
            ..eggpool_wire::ir::ReasoningIntent::default()
        },
        ReasoningControl::Unspecified => {
            if let Some(tokens) = request.thinking_budget {
                eggpool_wire::ir::ReasoningIntent::fixed(tokens as u64)
            } else if let Some(label) = &request.reasoning_effort {
                eggpool_wire::ir::ReasoningIntent {
                    requested: Some(true),
                    mode: ReasoningMode::Effort,
                    effort: Some(label.clone()),
                    ..eggpool_wire::ir::ReasoningIntent::default()
                }
            } else {
                eggpool_wire::ir::ReasoningIntent::default()
            }
        }
    }
}

/// Encode a canonical request for a finite shared wire surface.
pub fn encode(
    request: &CanonicalRequest,
    surface: WireSurface,
    include_stream_usage: bool,
) -> Result<Value, ProviderError> {
    let mut value = encode_request_for_surface(
        request,
        surface,
        &RequestEncodeOptions {
            include_stream_usage,
        },
    )
    .map_err(|error| {
        // Keep the kernel's typed reason and structural field: collapsing
        // every encoding failure into one opaque string made wire breaks
        // undiagnosable in the field (a broken tool pair after failed
        // compaction and a genuinely unsupported feature reported
        // identically). The `wire_encode` code and the historical message
        // prefix are preserved so existing matchers keep matching.
        ProviderError::api(
            "wire_encode",
            format!(
                "shared provider request encoding failed: {:?} at {} (source {:?} -> target {:?})",
                error.reason,
                error.field.as_deref().unwrap_or("request"),
                error.source_surface,
                error.target_surface,
            ),
        )
    })?
    .value;
    // CodeGG's direct OpenAI Chat contract still uses `max_tokens`. The
    // upstream canonical codec uses the newer `max_completion_tokens` form;
    // keep this closed compatibility correction at the application bridge.
    if surface == WireSurface::OpenaiChatCompletions {
        if let Some(value) = value.as_object_mut() {
            if let Some(max_tokens) = value.remove("max_completion_tokens") {
                value.insert("max_tokens".into(), max_tokens);
            }
        }
    }
    Ok(value)
}

#[derive(Debug)]
struct AudioInputMarker {
    marker: String,
    data: String,
    media_type: String,
}

fn prepare_audio_request(
    request: &ChatRequest,
    family: crate::media_bounds::ProviderMediaFamily,
) -> Result<(ChatRequest, Vec<AudioInputMarker>), ProviderError> {
    let mut kernel_request = request.clone();
    let mut audio_inputs = Vec::new();
    for (message_index, message) in kernel_request.messages.iter_mut().enumerate() {
        let content = match message {
            Message::User { content } => content,
            Message::Assistant { content, .. } => {
                if content
                    .iter()
                    .any(|part| matches!(part, ContentPart::Audio { .. }))
                {
                    return Err(ProviderError::api(
                        "media_capability_mismatch",
                        format!(
                            "media_capability_mismatch kind=audio model={} family={} role=assistant",
                            request.model,
                            family.as_str()
                        ),
                    ));
                }
                continue;
            }
            Message::System { .. } | Message::Tool { .. } => continue,
        };
        for (part_index, part) in content.iter_mut().enumerate() {
            let ContentPart::Audio { data, media_type } = part else {
                continue;
            };
            let mut marker = format!("__codegg_audio_{message_index}_{part_index}__");
            while request.messages.iter().any(|message| match message {
                Message::User { content } | Message::Assistant { content, .. } => content
                    .iter()
                    .any(|part| matches!(part, ContentPart::Text { text } if text.as_str() == marker)),
                Message::System { content } => content.as_str() == marker,
                Message::Tool { content, .. } => content.as_str() == marker,
            }) {
                marker.push('_');
            }
            audio_inputs.push(AudioInputMarker {
                marker: marker.clone(),
                data: data.to_string(),
                media_type: media_type.to_string(),
            });
            *part = ContentPart::Text {
                text: marker.into(),
            };
        }
    }
    Ok((kernel_request, audio_inputs))
}

fn inject_audio_inputs<F>(
    body: &mut Value,
    audio_inputs: Vec<AudioInputMarker>,
    messages_key: &str,
    parts_key: &str,
    surface: &str,
    encode_part: F,
) -> Result<(), ProviderError>
where
    F: Fn(&AudioInputMarker) -> Result<Value, ProviderError>,
{
    for audio in audio_inputs {
        let audio_part = encode_part(&audio)?;
        let mut matches = 0;
        if let Some(messages) = body.get_mut(messages_key).and_then(Value::as_array_mut) {
            for message in messages
                .iter_mut()
                .filter(|message| message.get("role").and_then(Value::as_str) == Some("user"))
            {
                if let Some(content) = message.get_mut(parts_key) {
                    match content {
                        Value::String(text) if text == &audio.marker => {
                            *content = Value::Array(vec![audio_part.clone()]);
                            matches += 1;
                        }
                        Value::Array(parts) => {
                            for part in parts {
                                if part.as_str() == Some(audio.marker.as_str())
                                    || part.get("text").and_then(Value::as_str)
                                        == Some(audio.marker.as_str())
                                {
                                    *part = audio_part.clone();
                                    matches += 1;
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        if matches != 1 {
            return Err(ProviderError::api(
                "wire_encode",
                format!("shared {surface} encoding did not preserve one audio input marker"),
            ));
        }
    }
    Ok(())
}

fn openai_audio_format(media_type: &str) -> Option<&'static str> {
    match media_type.to_ascii_lowercase().as_str() {
        "audio/wav" | "audio/x-wav" => Some("wav"),
        "audio/mpeg" | "audio/mp3" => Some("mp3"),
        _ => None,
    }
}

fn openai_audio_part(
    audio: &AudioInputMarker,
    request: &ChatRequest,
    family: crate::media_bounds::ProviderMediaFamily,
) -> Result<Value, ProviderError> {
    let format = openai_audio_format(&audio.media_type).ok_or_else(|| {
        ProviderError::api(
            "media_capability_mismatch",
            format!(
                "media_capability_mismatch kind=audio model={} family={} media_type={}",
                request.model,
                family.as_str(),
                audio.media_type
            ),
        )
    })?;
    Ok(serde_json::json!({
        "type": "input_audio",
        "input_audio": {"data": audio.data, "format": format}
    }))
}

/// Encode the common OpenAI Chat request grammar through the shared kernel.
pub fn encode_openai_chat(
    request: &ChatRequest,
    tool_choice: Option<&ToolChoice>,
    include_stream_usage: bool,
) -> Result<Value, ProviderError> {
    crate::media_bounds::validate_request_media(
        request,
        crate::media_bounds::ProviderMediaFamily::OpenAiChatCompletions,
    )?;
    let (kernel_request, audio_inputs) = prepare_audio_request(
        request,
        crate::media_bounds::ProviderMediaFamily::OpenAiChatCompletions,
    )?;
    let mut canonical = canonical_request(&kernel_request, tool_choice);
    if request.tools.is_none() {
        // The shared codec validates that a selected tool choice has a tool
        // collection. Existing CodeGG providers omitted tool choice entirely
        // when the request had no tools field.
        canonical.tool_choice = None;
    }
    let mut body = encode(
        &canonical,
        WireSurface::OpenaiChatCompletions,
        include_stream_usage,
    )?;
    // Historical CodeGG providers emitted tool_choice only when callers
    // supplied a tools field, including an explicitly empty one.
    if request.tools.is_none() {
        if let Some(object) = body.as_object_mut() {
            object.remove("tool_choice");
        }
    } else if request.tools.as_ref().is_some_and(Vec::is_empty) {
        // The canonical IR normalizes absent and empty tool collections;
        // preserve the existing OpenAI Chat distinction at the CodeGG edge.
        body["tools"] = Value::Array(Vec::new());
    }
    let assistant_text: Vec<String> = crate::project_tool_call_history(&request.messages)
        .iter()
        .filter_map(|message| match message {
            Message::Assistant { content, .. } => Some(
                content
                    .iter()
                    .filter_map(|part| match part {
                        ContentPart::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<String>(),
            ),
            _ => None,
        })
        .collect();
    if let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) {
        for (message, text) in messages
            .iter_mut()
            .filter(|message| message.get("role").and_then(Value::as_str) == Some("assistant"))
            .zip(assistant_text)
        {
            // Preserve CodeGG's established Chat Completions assistant
            // content spelling, including text accompanying tool calls.
            message["content"] = Value::String(text);
        }
    }
    inject_audio_inputs(
        &mut body,
        audio_inputs,
        "messages",
        "content",
        "OpenAI Chat",
        |audio| {
            openai_audio_part(
                audio,
                request,
                crate::media_bounds::ProviderMediaFamily::OpenAiChatCompletions,
            )
        },
    )?;
    Ok(body)
}

/// Encode the common OpenAI Responses request grammar through the shared
/// kernel, for a direct **stateless** provider request.
///
/// This is deliberately the ordinary provider surface supplied by
/// `eggpool-wire`. It is not CodeGG's hosted/stateful Responses program
/// subsystem (`crate::responses_api`), which owns a different contract and is
/// explicitly out of scope for multi-surface dispatch.
///
/// # `tool_choice` is clamped to `"auto"`
///
/// The OpenCode Go OpenAI-Responses gateway accepts `tool_choice: "auto"` and
/// rejects every other value — including the object/named-function form — with
/// a hard 400. Sending a constraint this gateway cannot honour would turn a
/// request that merely *has* tools into a failed one, so a non-auto selection
/// is dropped here instead of being forwarded.
///
/// This is a limitation of that one gateway, not of the Responses grammar:
/// OpenAI's own Responses surface and the Chat surface both honour `required`,
/// `none`, and the named-function form, and `encode_openai_chat` is
/// deliberately left unclamped. `Auto` is the only value that survives here.
///
/// Dropping the selection *omits* the key rather than encoding `"none"`,
/// leaving tool calling at the gateway's default. That is what the clamp means.
pub fn encode_openai_responses(
    request: &ChatRequest,
    include_stream_usage: bool,
) -> Result<Value, ProviderError> {
    crate::media_bounds::validate_request_media(
        request,
        crate::media_bounds::ProviderMediaFamily::ResponsesApi,
    )?;
    let (kernel_request, audio_inputs) = prepare_audio_request(
        request,
        crate::media_bounds::ProviderMediaFamily::ResponsesApi,
    )?;
    let mut canonical = canonical_request(&kernel_request, None);
    if request.tools.is_none() {
        // The shared codec validates that a selected tool choice has a tool
        // collection; without a tools field there is nothing to select from.
        canonical.tool_choice = None;
    }
    // Gateway clamp: only `auto` survives on this surface. Clearing the
    // canonical selection is what removes the key — the shared codec emits
    // `tool_choice` only for `Some`, exactly as the arm above relies on.
    if canonical
        .tool_choice
        .as_ref()
        .is_some_and(|choice| choice.mode != ToolChoiceMode::Auto)
    {
        canonical.tool_choice = None;
    }
    let mut body = encode(
        &canonical,
        WireSurface::OpenaiResponses,
        include_stream_usage,
    )?;
    inject_audio_inputs(
        &mut body,
        audio_inputs,
        "input",
        "content",
        "OpenAI Responses",
        |audio| {
            openai_audio_part(
                audio,
                request,
                crate::media_bounds::ProviderMediaFamily::ResponsesApi,
            )
        },
    )?;
    Ok(body)
}

/// Adapt a direct stateless Responses SSE byte stream through the shared
/// kernel. Cancellation policy remains a CodeGG transport concern and is
/// supplied by the caller.
///
/// No per-chunk deadline is imposed here: stream liveness is owned by the
/// agent layer, which already bounds a long stream.
pub fn openai_responses_stream<S, B, E>(
    stream: S,
    policy: Option<std::sync::Arc<crate::ProviderWirePolicy>>,
) -> crate::EventStream
where
    S: Stream<Item = Result<B, E>> + Send + Unpin + 'static,
    B: AsRef<[u8]> + Send + 'static,
    E: Display + Send + 'static,
{
    shared_stream(
        stream,
        eggpool_wire::codec::StreamAdapterKind::OpenaiResponsesSse,
        policy,
    )
}

pub(crate) fn encode_gemini(request: &ChatRequest) -> Result<Value, ProviderError> {
    crate::media_bounds::validate_request_media(
        request,
        crate::media_bounds::ProviderMediaFamily::Gemini,
    )?;
    let (kernel_request, audio_inputs) =
        prepare_audio_request(request, crate::media_bounds::ProviderMediaFamily::Gemini)?;
    let mut canonical = canonical_request(&kernel_request, None);
    if let Some(system) = request.system.as_deref().filter(|_| {
        !canonical
            .messages
            .iter()
            .any(|message| message.role == CanonicalRole::System)
    }) {
        canonical.messages.insert(0, system_message(system));
    }
    let mut body = encode(&canonical, WireSurface::GeminiGenerateContent, false)?;
    inject_audio_inputs(
        &mut body,
        audio_inputs,
        "contents",
        "parts",
        "Gemini",
        |audio| {
            Ok(serde_json::json!({
                "inline_data": {"mime_type": audio.media_type, "data": audio.data}
            }))
        },
    )?;
    Ok(body)
}

/// Encode the Anthropic Messages request grammar for a **direct** provider.
///
/// This is a shared codec helper, deliberately not a provider identity. A
/// provider whose models resolve to the Messages surface (for example OpenCode
/// Go) reuses this encoding without inheriting the dedicated Anthropic
/// provider's base-URL or `anthropic-version` assumptions; those are transport
/// concerns the caller owns.
pub fn encode_anthropic_messages(request: &ChatRequest) -> Result<Value, ProviderError> {
    crate::media_bounds::validate_request_media(
        request,
        crate::media_bounds::ProviderMediaFamily::Anthropic,
    )?;
    let mut canonical = canonical_request(request, None);
    if let Some(system) = request.system.as_deref().filter(|_| {
        !canonical
            .messages
            .iter()
            .any(|message| message.role == eggpool_wire::ir::CanonicalRole::System)
    }) {
        canonical.messages.insert(0, system_message(system));
    }
    let mut body = encode(&canonical, WireSurface::AnthropicMessages, false)?;
    // CodeGG's established Messages contract always represents message content
    // as typed blocks, even when the shared codec can compact text.
    if let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) {
        for message in messages {
            if let Some(text) = message.get("content").and_then(Value::as_str) {
                message["content"] = serde_json::json!([{ "type": "text", "text": text }]);
            }
        }
    }
    Ok(body)
}

/// Preserve each provider's qualified OpenAI-compatible omission contract.
pub fn omit_openai_fields(body: &mut Value, fields: &[&str]) {
    if let Some(object) = body.as_object_mut() {
        for field in fields {
            object.remove(*field);
        }
    }
}

/// Adapt an OpenAI Chat byte stream through the shared SSE decoder.
///
/// No per-chunk deadline is imposed here: stream liveness is owned by the
/// agent layer, which already bounds a long stream.
pub fn openai_chat_stream<S, B, E>(
    stream: S,
    policy: Option<std::sync::Arc<crate::ProviderWirePolicy>>,
) -> crate::EventStream
where
    S: Stream<Item = Result<B, E>> + Send + Unpin + 'static,
    B: AsRef<[u8]> + Send + 'static,
    E: Display + Send + 'static,
{
    shared_stream(
        stream,
        eggpool_wire::codec::StreamAdapterKind::OpenaiChatSse,
        policy,
    )
}

/// Adapt a provider byte stream with the pinned kernel's family-specific SSE decoder.
pub fn shared_stream<S, B, E>(
    stream: S,
    adapter: eggpool_wire::codec::StreamAdapterKind,
    policy: Option<std::sync::Arc<crate::ProviderWirePolicy>>,
) -> crate::EventStream
where
    S: Stream<Item = Result<B, E>> + Send + Unpin + 'static,
    B: AsRef<[u8]> + Send + 'static,
    E: Display + Send + 'static,
{
    let openai_policy = adapter == eggpool_wire::codec::StreamAdapterKind::OpenaiChatSse;
    let decoder = SharedStreamDecoder::new(adapter);
    Box::pin(unfold(
        (stream, decoder, VecDeque::new(), false),
        move |(mut stream, mut decoder, mut pending, mut finished)| {
            let policy = policy.clone();
            async move {
                loop {
                    if let Some(event) = pending.pop_front() {
                        let event = if openai_policy {
                            normalize_openai_event(event, policy.as_deref())
                        } else {
                            normalize_private_reasoning_event(event, policy.as_deref())
                        };
                        if let Some(event) = event {
                            return Some((event, (stream, decoder, pending, finished)));
                        }
                        return Some((
                            Ok(ChatEvent::StreamActivity),
                            (stream, decoder, pending, finished),
                        ));
                    }
                    if finished {
                        return None;
                    }
                    let next = stream.next().await;
                    match next {
                        Some(Ok(bytes)) => match decoder.push(bytes.as_ref()) {
                            Ok(events) => {
                                if events.is_empty() && !bytes.as_ref().is_empty() {
                                    pending.push_back(Ok(ChatEvent::StreamActivity));
                                } else {
                                    pending.extend(events.into_iter().map(Ok));
                                }
                            }
                            Err(error) => {
                                pending.push_back(Err(error));
                                finished = true;
                            }
                        },
                        Some(Err(error)) => {
                            pending.push_back(Err(ProviderError::Stream(error.to_string())));
                            finished = true;
                        }
                        None => {
                            finished = true;
                            match decoder.finish() {
                                Ok(events) => pending.extend(events.into_iter().map(Ok)),
                                Err(error) => pending.push_back(Err(error)),
                            }
                        }
                    }
                }
            }
        },
    ))
}

fn normalize_private_reasoning_event(
    event: Result<ChatEvent, ProviderError>,
    policy: Option<&crate::ProviderWirePolicy>,
) -> Option<Result<ChatEvent, ProviderError>> {
    match event {
        Ok(ChatEvent::ReasoningDelta(_))
            if !policy.is_some_and(|policy| policy.include_reasoning_content) =>
        {
            None
        }
        other => Some(other),
    }
}

fn normalize_openai_event(
    event: Result<ChatEvent, ProviderError>,
    policy: Option<&crate::ProviderWirePolicy>,
) -> Option<Result<ChatEvent, ProviderError>> {
    let Some(policy) = policy else {
        return Some(event);
    };
    match event {
        Ok(ChatEvent::ReasoningDelta(_)) if !policy.include_reasoning_content => {
            // Preserve the existing conservative policy: private deltas are
            // visible only to explicitly opted-in compatible adapters.
            None
        }
        Ok(ChatEvent::ToolCall(mut call)) => {
            let wire_name = call.name.to_string();
            let canonical = policy
                .tool_aliases
                .iter()
                .find_map(|(name, alias)| (alias == &wire_name).then_some(name.as_str()))
                .unwrap_or(wire_name.as_str());
            if let Some(args) = call.arguments.as_object_mut() {
                if let Some(aliases) = policy.argument_aliases.get(&wire_name) {
                    for (name, alias) in aliases {
                        if let Some(value) = args.remove(alias) {
                            args.insert(name.clone(), value);
                        }
                    }
                }
            }
            call.name = canonical.to_string().into();
            Some(Ok(ChatEvent::ToolCall(call)))
        }
        other => Some(other),
    }
}

/// Convert one decoded canonical stream event to CodeGG events, accumulating
/// tool-call fragments until the shared kernel declares a complete call.
pub fn push_event(
    accumulator: &mut CanonicalToolCallAccumulator,
    event: &CanonicalEvent,
) -> Result<Vec<ChatEvent>, ProviderError> {
    let mut output = Vec::new();
    match event.event_type {
        CanonicalEventType::TextDelta => {
            if let Some(delta) = event.delta.as_ref() {
                output.push(ChatEvent::TextDelta(delta.clone().into()));
            }
        }
        CanonicalEventType::ReasoningDelta => {
            if let Some(delta) = event.delta.as_ref() {
                output.push(ChatEvent::ReasoningDelta(delta.clone().into()));
            }
        }
        CanonicalEventType::Error => {
            return Err(ProviderError::Stream(
                "provider stream reported an error".to_string(),
            ));
        }
        _ => {}
    }
    let completed = if matches!(
        event.event_type,
        CanonicalEventType::ToolCallStart
            | CanonicalEventType::ToolCallArgumentsDelta
            | CanonicalEventType::ToolCallStop
            | CanonicalEventType::ContentStop
            | CanonicalEventType::ResponseComplete
            | CanonicalEventType::ResponseIncomplete
            | CanonicalEventType::Error
    ) {
        match accumulator.push(event) {
            Ok(completed) => completed,
            // `ContentStop` / `ResponseComplete` / `ResponseIncomplete` /
            // `Error` describe the *stream*, not a tool call, and upstreams
            // close with more than one terminator shape: an Anthropic reply
            // sends `message_delta` and then `message_stop`, both of which the
            // shared decoder turns into `ResponseComplete`, so the accumulator
            // sees a second terminal event and reports post-terminal
            // corruption. Both failures below are expected dialect, not
            // corruption: a stream-terminating event with no identity has
            // nothing to flush, and a repeated terminator is already
            // terminal. Genuine `ToolCallStart`/`ArgumentsDelta`/`ToolCallStop`
            // keep failing closed, so real tool-call corruption is still
            // caught.
            Err(
                err @ (eggpool_wire::tool_calls::ToolCallAccumulatorError::MissingIdentity
                | eggpool_wire::tool_calls::ToolCallAccumulatorError::PostTerminalData),
            ) if matches!(
                event.event_type,
                CanonicalEventType::ContentStop
                    | CanonicalEventType::ResponseComplete
                    | CanonicalEventType::ResponseIncomplete
                    | CanonicalEventType::Error
            ) =>
            {
                let _ = err;
                // The accumulator latches `terminal` on any push error and drops its
                // in-flight calls, so rebuild it rather than reject every tool call
                // still to come in this stream.
                *accumulator = CanonicalToolCallAccumulator::new();
                Vec::new()
            }
            Err(err) => {
                return Err(ProviderError::api(
                    "provider_stream",
                    format!("provider stream tool-call state was invalid: {err}"),
                ));
            }
        }
    } else {
        Vec::new()
    };
    for call in completed {
        let arguments: Value = serde_json::from_str(&call.arguments).map_err(|_| {
            ProviderError::api(
                "malformed_tool_arguments",
                "provider tool arguments were malformed",
            )
        })?;
        output.push(ChatEvent::ToolCall(ToolCall {
            id: call
                .call_id
                .unwrap_or_else(|| call.source_index.map(|v| v.to_string()).unwrap_or_default())
                .into(),
            name: call.name.into(),
            arguments,
        }));
    }
    Ok(output)
}

/// Per-SSE-frame byte bound for the shared stream decoder.
///
/// 8 MiB keeps the decoder's memory bounded (it is a guard, not a budget) while
/// comfortably covering a large completed response. It is applied here rather
/// than by editing the shared crate so the bound is owned by the caller that
/// knows which wire surface it is decoding.
const MAX_SSE_FRAME_BYTES: usize = 8 * 1024 * 1024;

/// Per-stream adapter that keeps SSE framing, canonical decoding, and bounded
/// completed-call accumulation in one request-owned value.
pub struct SharedStreamDecoder {
    /// Which dialect this stream speaks. Identity repair below is Chat-only:
    /// every other surface already carries an identity on every fragment.
    adapter: eggpool_wire::codec::StreamAdapterKind,
    decoder: eggpool_wire::stream::StreamEventDecoder,
    calls: CanonicalToolCallAccumulator,
    terminal: bool,
    finish_reason: Option<String>,
    usage: Option<eggpool_wire::ir::CanonicalUsage>,
    /// Counts read off a frame the shared decoder does not treat as usage.
    observed_tokens: Option<TokenUsage>,
    raw_sse_frame: Vec<u8>,
    reported_allowance_micros: Option<u64>,
    /// Content-block indices that opened a tool call in this stream.
    ///
    /// An Anthropic stream closes *every* content block with one `ContentStop`
    /// event, text and reasoning blocks included. Only the boundary of a block
    /// that opened a tool call describes a tool call, so the decoder records
    /// which indices actually opened one and routes only those.
    tool_call_indices: BTreeSet<usize>,
    /// Chat tool calls this bridge has opened and not yet closed.
    ///
    /// Used only to attribute a fragment that arrives with no identity at all
    /// to the single call that could own it. Empty when the dialect always
    /// keys its fragments.
    chat_inflight: Vec<ChatInflightCall>,
    /// Counter behind the synthetic ids minted for unkeyed Chat openings.
    chat_synthetic: usize,
}

/// One Chat tool call the bridge has opened and not yet closed.
#[derive(Debug, Clone)]
struct ChatInflightCall {
    call_id: Option<String>,
    index: Option<usize>,
}

impl SharedStreamDecoder {
    pub fn new(adapter: eggpool_wire::codec::StreamAdapterKind) -> Self {
        Self {
            adapter,
            decoder: eggpool_wire::stream::StreamEventDecoder::with_limit(
                adapter,
                MAX_SSE_FRAME_BYTES,
            ),
            calls: CanonicalToolCallAccumulator::new(),
            terminal: false,
            finish_reason: None,
            usage: None,
            observed_tokens: None,
            raw_sse_frame: Vec::new(),
            reported_allowance_micros: None,
            tool_call_indices: BTreeSet::new(),
            chat_inflight: Vec::new(),
            chat_synthetic: 0,
        }
    }

    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<ChatEvent>, ProviderError> {
        self.observe_billing_frames(bytes);
        // Preserve the decoder's own reason. Collapsing every failure mode into
        // one opaque string made provider stream bugs undiagnosable in the
        // field — an oversized SSE frame, an early EOF, and a malformed event
        // all reported identically.
        let events = self.decoder.push(bytes).map_err(|e| {
            ProviderError::api(
                "provider_stream",
                format!("provider stream framing or decoding failed: {e}"),
            )
        })?;
        self.consume_events(&events)
    }

    pub fn finish(&mut self) -> Result<Vec<ChatEvent>, ProviderError> {
        if !self.raw_sse_frame.is_empty() {
            self.observe_billing_frame();
            self.raw_sse_frame.clear();
        }
        if let Some(allowance_micros) = self.reported_allowance_micros {
            crate::request_budget::observe_opencode_go_allowance(allowance_micros)?;
        }
        let (events, summary) = self.decoder.finalize_events().map_err(|_| {
            ProviderError::api(
                "provider_stream",
                "provider stream ended with malformed framing",
            )
        })?;
        if summary.outcome != eggpool_wire::stream::StreamTerminalOutcome::Success
            || summary.parser_error_count > 0
            || summary.incomplete_frame_at_eof
        {
            return Err(ProviderError::api(
                "provider_stream",
                "provider stream did not complete cleanly",
            ));
        }
        if summary.usage.is_some() {
            self.usage = summary.usage;
        }
        let mut output = self.consume_events(&events)?;
        self.calls.finish().map_err(|_| {
            ProviderError::api(
                "provider_stream",
                "provider stream ended without complete tool-call state",
            )
        })?;
        if self.terminal {
            let mut reported_usage = match self.usage.as_ref() {
                Some(usage) => token_usage(usage, self.reported_allowance_micros),
                None => self.observed_tokens.clone().unwrap_or_default(),
            };
            reported_usage.provider_allowance_micros = self.reported_allowance_micros;
            output.push(ChatEvent::Finish {
                stop_reason: self
                    .finish_reason
                    .take()
                    .unwrap_or_else(|| "stop".into())
                    .into(),
                usage: reported_usage,
            });
        }
        Ok(output)
    }

    fn observe_billing_frames(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.raw_sse_frame.push(*byte);
            if self.raw_sse_frame.ends_with(b"\n\n") || self.raw_sse_frame.ends_with(b"\r\n\r\n") {
                self.observe_billing_frame();
                self.raw_sse_frame.clear();
                continue;
            }
            if self.raw_sse_frame.len() > MAX_SSE_FRAME_BYTES {
                self.raw_sse_frame.clear();
            }
        }
    }

    fn observe_billing_frame(&mut self) {
        let mut data = Vec::new();
        for line in self.raw_sse_frame.split(|byte| *byte == b'\n') {
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            let Some(value) = line.strip_prefix(b"data:") else {
                continue;
            };
            let value = value.strip_prefix(b" ").unwrap_or(value);
            if !data.is_empty() {
                data.push(b'\n');
            }
            data.extend_from_slice(value);
        }
        let Ok(frame) = serde_json::from_slice::<serde_json::Value>(&data) else {
            return;
        };
        let Some(usage) = frame.get("usage").or_else(|| {
            frame
                .get("response")
                .and_then(|response| response.get("usage"))
        }) else {
            return;
        };
        // The counts ride on whichever frame carried them. The shared decoder
        // surfaces usage only from a usage-only frame, so a gateway that
        // attaches usage to the finish frame is read here instead.
        if let Some(tokens) = observed_token_usage(usage) {
            self.observed_tokens = Some(tokens);
        }
        let Some(allowance) = usage
            .get("opencode")
            .and_then(|opencode| opencode.get("allowance"))
            .and_then(serde_json::Value::as_f64)
            .filter(|allowance| allowance.is_finite() && *allowance >= 0.0)
        else {
            return;
        };
        let micros = (allowance * 1_000_000.0).round();
        if micros.is_finite() && micros >= 0.0 && micros <= u64::MAX as f64 {
            self.reported_allowance_micros = Some(micros as u64);
        }
    }

    fn consume_events(
        &mut self,
        events: &[CanonicalEvent],
    ) -> Result<Vec<ChatEvent>, ProviderError> {
        let mut output = Vec::new();
        for event in events {
            if let Some(usage) = event.usage.as_ref() {
                self.usage = Some(usage.clone());
            }
            if self.terminal {
                if matches!(
                    event.event_type,
                    CanonicalEventType::Error | CanonicalEventType::ResponseIncomplete
                ) {
                    return Err(ProviderError::api(
                        "provider_stream",
                        "provider stream failed after terminal completion",
                    ));
                }
                continue;
            }
            // An Anthropic upstream closes with `message_delta` then `message_stop`,
            // and the decoder maps both to one `ResponseComplete`. A second terminal
            // event reads as post-terminal corruption, so fold it here.
            let duplicate_terminator =
                event.event_type == CanonicalEventType::ResponseComplete && self.terminal;
            // Chat upstreams repeat `"id": ""` / `"name": ""` on every continuation
            // fragment, which the shared decoder reads as a fresh tool call with no
            // identity. Repair it before the accumulator sees any of it.
            let mut owned = event.clone();
            let forwards = self.repair_chat_identity(&mut owned);
            let event = &owned;
            if event.event_type == CanonicalEventType::ToolCallStart && forwards {
                if let Some(index) = event.index {
                    self.tool_call_indices.insert(index);
                }
            }
            // `ContentStop` closes text and reasoning blocks too, but only a block
            // that opened a tool call is a boundary. A text block's index has no
            // tool-call identity, and the accumulator latches `terminal` on any push
            // error, poisoning every later call in the turn.
            let closes_a_tool_call = match event.event_type {
                CanonicalEventType::ContentStop => {
                    event.call_id.is_some()
                        || event
                            .index
                            .is_some_and(|index| self.tool_call_indices.contains(&index))
                }
                _ => true,
            };
            if !duplicate_terminator && closes_a_tool_call && forwards {
                let produced = push_event(&mut self.calls, event);
                match produced {
                    Ok(events) => {
                        self.track_chat_closure(event);
                        output.extend(events);
                    }
                    Err(error) => {
                        // The accumulator latches terminal and drops every
                        // in-flight call on any push error. Mirror that here so
                        // a later fragment can never be attributed to a call
                        // the accumulator has already discarded.
                        self.chat_inflight.clear();
                        return Err(error);
                    }
                }
            }
            if event.event_type == CanonicalEventType::ResponseComplete {
                self.terminal = true;
                self.chat_inflight.clear();
                // Keep the first non-empty stop reason: the trailing
                // `message_stop`-derived event carries none.
                if event.finish_reason.is_some() {
                    self.finish_reason = event.finish_reason.clone();
                }
            }
            if matches!(
                event.event_type,
                CanonicalEventType::ResponseIncomplete | CanonicalEventType::Error
            ) {
                self.chat_inflight.clear();
            }
        }
        Ok(output)
    }

    /// Normalize OpenAI-Chat tool-call identity before the accumulator sees it.
    ///
    /// Returns whether the event still describes a tool-call boundary that
    /// should be forwarded.
    ///
    /// OpenCode Go's Chat surface encodes an absent field as an **empty
    /// string**, not as an omitted key: every continuation fragment carries
    /// `"id": ""` and `"name": ""` alongside its arguments. The shared
    /// decoder decides "this opens a tool call" from *presence* of `id` or
    /// `name`, so each continuation is decoded as a second `ToolCallStart`
    /// for a call that already exists. The accumulator then rejects the turn
    /// — `tool call identity conflicts with an active call`, or
    /// `tool call has no stable identity` once the empty id is filtered out —
    /// so identity-free fragments need normalization before accumulation.
    ///
    /// The repair is deliberately narrow and Chat-only:
    /// - An empty or whitespace-only `call_id`/`name` is treated as absent,
    ///   matching how every other dialect spells "not supplied".
    /// - A `ToolCallStart` that then carries neither a name nor a call id is
    ///   a continuation, not an opening, and is dropped. Its sibling
    ///   `ToolCallArgumentsDelta` still carries the payload.
    /// - A fragment with no identity at all is attributed to the single
    ///   in-flight call, and only then. With zero or several in flight it is
    ///   left alone so ambiguous multi-call turns still fail closed instead of
    ///   merging one call's arguments into another.
    fn repair_chat_identity(&mut self, event: &mut CanonicalEvent) -> bool {
        if self.adapter != eggpool_wire::codec::StreamAdapterKind::OpenaiChatSse {
            return true;
        }
        for field in [&mut event.call_id, &mut event.name] {
            if field
                .as_deref()
                .is_some_and(|value| value.trim().is_empty())
            {
                *field = None;
            }
        }
        match event.event_type {
            CanonicalEventType::ToolCallStart => {
                if event.name.is_none() && event.call_id.is_none() {
                    // A repeated empty fragment. Dropping it is what keeps the
                    // turn's single call from being opened a second time.
                    return false;
                }
                if event.call_id.is_none() && event.index.is_none() {
                    // A named opening that arrives with no key at all. The
                    // pre-kernel parser keyed these by position in the
                    // frame's `tool_calls` array; minting one identity per
                    // opening reproduces that without inventing a position.
                    self.chat_synthetic += 1;
                    event.call_id = Some(format!("chat_fallback_{}", self.chat_synthetic));
                }
                self.chat_inflight.push(ChatInflightCall {
                    call_id: event.call_id.clone(),
                    index: event.index,
                });
                true
            }
            CanonicalEventType::ToolCallArgumentsDelta | CanonicalEventType::ToolCallStop => {
                if event.call_id.is_none() && event.index.is_none() {
                    if let [only] = self.chat_inflight.as_slice() {
                        event.call_id = only.call_id.clone();
                        event.index = only.index;
                    }
                }
                true
            }
            _ => true,
        }
    }

    /// Retire a Chat call once the accumulator has accepted its boundary.
    fn track_chat_closure(&mut self, event: &CanonicalEvent) {
        if !matches!(
            event.event_type,
            CanonicalEventType::ToolCallStop | CanonicalEventType::ContentStop
        ) {
            return;
        }
        let identity = event
            .call_id
            .clone()
            .or_else(|| event.index.map(|i| i.to_string()));
        self.chat_inflight.retain(|call| {
            let candidate = call
                .call_id
                .clone()
                .or_else(|| call.index.map(|i| i.to_string()));
            candidate != identity
        });
    }
}

fn canonical_message(message: &Message, allow_private_reasoning: bool) -> CanonicalMessage {
    match message {
        Message::System { content } => {
            semantic_message(CanonicalRole::System, vec![text_block(content)])
        }
        Message::User { content } => semantic_message(
            CanonicalRole::User,
            content.iter().map(content_block).collect(),
        ),
        Message::Assistant {
            content,
            tool_calls,
        } => {
            let mut blocks: Vec<_> = content
                .iter()
                .filter_map(|part| match part {
                    ContentPart::Reasoning { text, visibility }
                        if allow_private_reasoning
                            && *visibility == crate::ReasoningVisibility::Private =>
                    {
                        Some(CanonicalContentBlock {
                            kind: CanonicalBlockKind::Reasoning,
                            text: Some(text.to_string()),
                            media: None,
                            call_id: None,
                            name: None,
                            arguments: None,
                            tool_input: None,
                            tool_kind: eggpool_wire::ir::CanonicalToolKind::Function,
                            is_error: false,
                            signature: None,
                            cache_control: None,
                            prompt_cache_breakpoint: None,
                        })
                    }
                    ContentPart::Reasoning { .. } => None,
                    _ => Some(content_block(part)),
                })
                .collect();
            for call in tool_calls {
                blocks.push(CanonicalContentBlock {
                    kind: CanonicalBlockKind::ToolCall,
                    text: None,
                    media: None,
                    call_id: Some(call.id.to_string()),
                    name: Some(call.name.to_string()),
                    arguments: Some(call.arguments.to_string()),
                    tool_input: call.arguments.as_object().cloned(),
                    tool_kind: eggpool_wire::ir::CanonicalToolKind::Function,
                    is_error: false,
                    signature: None,
                    cache_control: None,
                    prompt_cache_breakpoint: None,
                });
            }
            semantic_message(CanonicalRole::Assistant, blocks)
        }
        Message::Tool {
            tool_call_id,
            content,
        } => {
            let mut message = semantic_message(
                CanonicalRole::Tool,
                vec![CanonicalContentBlock {
                    kind: CanonicalBlockKind::ToolResult,
                    text: Some(content.to_string()),
                    media: None,
                    call_id: Some(tool_call_id.to_string()),
                    name: None,
                    arguments: None,
                    tool_input: None,
                    tool_kind: eggpool_wire::ir::CanonicalToolKind::Function,
                    is_error: false,
                    signature: None,
                    cache_control: None,
                    prompt_cache_breakpoint: None,
                }],
            );
            message.tool_call_id = Some(tool_call_id.to_string());
            message
        }
    }
}

fn content_block(part: &ContentPart) -> CanonicalContentBlock {
    match part {
        ContentPart::Text { text } => CanonicalContentBlock::text(text.as_str()),
        ContentPart::Image { image_url } => {
            let uri = image_url.url.as_str();
            let (media_type, data) = uri
                .strip_prefix("data:")
                .and_then(|rest| rest.split_once(';'))
                .and_then(|(kind, rest)| {
                    rest.strip_prefix("base64,")
                        .map(|body| (Some(kind.to_string()), Some(body.to_string())))
                })
                .unwrap_or((None, None));
            CanonicalContentBlock {
                kind: CanonicalBlockKind::Image,
                text: None,
                media: Some(MediaSource {
                    media_type,
                    data,
                    uri: if uri.starts_with("data:") {
                        None
                    } else {
                        Some(uri.to_string())
                    },
                    detail: None,
                    file_id: None,
                }),
                call_id: None,
                name: None,
                arguments: None,
                tool_input: None,
                tool_kind: eggpool_wire::ir::CanonicalToolKind::Function,
                is_error: false,
                signature: None,
                cache_control: None,
                prompt_cache_breakpoint: None,
            }
        }
        ContentPart::Audio { data, media_type } => CanonicalContentBlock {
            kind: CanonicalBlockKind::Audio,
            text: None,
            media: Some(MediaSource {
                media_type: Some(media_type.to_string()),
                data: Some(data.to_string()),
                uri: None,
                detail: None,
                file_id: None,
            }),
            call_id: None,
            name: None,
            arguments: None,
            tool_input: None,
            tool_kind: eggpool_wire::ir::CanonicalToolKind::Function,
            is_error: false,
            signature: None,
            cache_control: None,
            prompt_cache_breakpoint: None,
        },
        ContentPart::Document {
            data,
            media_type,
            name,
        } => CanonicalContentBlock {
            kind: CanonicalBlockKind::Document,
            text: None,
            media: Some(MediaSource {
                media_type: Some(media_type.to_string()),
                data: Some(data.to_string()),
                uri: None,
                detail: None,
                file_id: None,
            }),
            call_id: None,
            name: name.as_deref().map(ToString::to_string),
            arguments: None,
            tool_input: None,
            tool_kind: eggpool_wire::ir::CanonicalToolKind::Function,
            is_error: false,
            signature: None,
            cache_control: None,
            prompt_cache_breakpoint: None,
        },
        ContentPart::Reasoning { .. } => CanonicalContentBlock::text(""),
    }
}

fn semantic_message(role: CanonicalRole, content: Vec<CanonicalContentBlock>) -> CanonicalMessage {
    CanonicalMessage {
        role,
        content,
        tool_call_id: None,
        name: None,
        refusal: None,
    }
}

fn text_block(text: &str) -> CanonicalContentBlock {
    CanonicalContentBlock::text(text)
}

pub fn system_message(text: &str) -> CanonicalMessage {
    semantic_message(CanonicalRole::System, vec![text_block(text)])
}

fn response_format(format: &ResponseFormat) -> Map<String, Value> {
    let value = match format {
        ResponseFormat::JsonObject => serde_json::json!({"type": "json_object"}),
        ResponseFormat::JsonSchema {
            name,
            schema,
            strict,
        } => serde_json::json!({
            "type": "json_schema", "json_schema": {"name": name, "schema": schema, "strict": strict}
        }),
    };
    value.as_object().cloned().unwrap_or_default()
}

fn presence<T>(value: Option<T>) -> eggpool_wire::ir::Presence<T> {
    value.map_or(
        eggpool_wire::ir::Presence::Missing,
        eggpool_wire::ir::Presence::Value,
    )
}

/// Token counts carried by a wire `usage` object, when it reports any.
/// Absent counts stay absent rather than becoming a turn that spent nothing.
fn observed_token_usage(usage: &serde_json::Value) -> Option<TokenUsage> {
    let count = |value: Option<&serde_json::Value>| {
        value
            .and_then(serde_json::Value::as_u64)
            .map(|value| value.min(usize::MAX as u64) as usize)
    };
    let input = count(usage.get("prompt_tokens"));
    let output = count(usage.get("completion_tokens"));
    let total = count(usage.get("total_tokens"));
    if input.is_none() && output.is_none() && total.is_none() {
        return None;
    }
    Some(TokenUsage {
        input_tokens: input.unwrap_or_default(),
        output_tokens: output.unwrap_or_default(),
        total_tokens: total.unwrap_or_default(),
        reasoning_tokens: count(
            usage
                .get("completion_tokens_details")
                .and_then(|details| details.get("reasoning_tokens")),
        )
        .unwrap_or_default(),
        cached_tokens: count(
            usage
                .get("prompt_tokens_details")
                .and_then(|details| details.get("cached_tokens")),
        ),
        cache_write_tokens: None,
        provider_allowance_micros: None,
    })
}

fn token_usage(
    usage: &eggpool_wire::ir::CanonicalUsage,
    provider_allowance_micros: Option<u64>,
) -> TokenUsage {
    let bounded = |value: Option<u64>| value.unwrap_or_default().min(usize::MAX as u64) as usize;
    let cache_write_tokens =
        if usage.cache_counter_status != eggpool_wire::ir::CacheCounterStatus::Reported {
            None
        } else {
            match (
                usage.cache_creation_input_tokens,
                usage.cache_write_input_tokens,
            ) {
                (Some(creation), Some(write)) if creation == write => Some(creation),
                (Some(_), Some(_)) => None,
                (Some(value), None) | (None, Some(value)) => Some(value),
                (None, None) => None,
            }
            .map(|value| value.min(usize::MAX as u64) as usize)
        };
    TokenUsage {
        input_tokens: bounded(usage.input_tokens),
        output_tokens: bounded(usage.output_tokens),
        total_tokens: bounded(usage.total_tokens),
        reasoning_tokens: bounded(usage.reasoning_tokens),
        cached_tokens: usage
            .cached_input_tokens
            .map(|value| value.min(usize::MAX as u64) as usize),
        cache_write_tokens,
        provider_allowance_micros,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opencode_go_allowance_extension_is_preserved_as_integer_micros() {
        let mut decoder =
            SharedStreamDecoder::new(eggpool_wire::codec::StreamAdapterKind::OpenaiChatSse);
        decoder
            .raw_sse_frame
            .extend_from_slice(b"data: {\"usage\":{\"opencode\":{\"allowance\":1.234567}}}\n\n");
        decoder.observe_billing_frame();
        assert_eq!(decoder.reported_allowance_micros, Some(1_234_567));

        decoder
            .raw_sse_frame
            .extend_from_slice(b"data: {\"usage\":{\"opencode\":{\"allowance\":-1}}}\n\n");
        decoder.observe_billing_frame();
        assert_eq!(decoder.reported_allowance_micros, Some(1_234_567));
    }

    /// The OpenCode Go gateway reports usage on the frame that carries the
    /// finish reason, not a separate usage-only frame. Losing it there makes
    /// every usage consumer report zeros for a turn that really spent tokens.
    #[test]
    fn finish_frame_usage_reaches_the_finish_event() {
        let mut decoder =
            SharedStreamDecoder::new(eggpool_wire::codec::StreamAdapterKind::OpenaiChatSse);
        decoder
            .push(b"data: {\"id\":\"gw-1\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"finish_reason\":null,\"delta\":{\"content\":\"hi\"}}]}\n\n")
            .expect("content frame decodes");
        decoder
            .push(b"data: {\"id\":\"gw-1\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"finish_reason\":\"stop\",\"delta\":{}}],\"usage\":{\"prompt_tokens\":32,\"completion_tokens\":15,\"total_tokens\":47,\"prompt_tokens_details\":{\"cached_tokens\":4},\"cost\":0,\"opencode\":{\"allowance\":0.00000828}}}\n\n")
            .expect("finish frame decodes");
        decoder
            .push(b"data: [DONE]\n\n")
            .expect("terminal frame decodes");
        let events = decoder.finish().expect("stream finalizes");
        let usage = events
            .iter()
            .find_map(|event| match event {
                ChatEvent::Finish { usage, .. } => Some(usage.clone()),
                _ => None,
            })
            .expect("the stream ends with a finish event");
        assert_eq!(
            usage.input_tokens, 32,
            "prompt tokens are carried, not zero"
        );
        assert_eq!(usage.output_tokens, 15, "completion tokens are carried");
        assert_eq!(usage.total_tokens, 47, "the reported total is carried");
        assert_eq!(usage.cached_tokens, Some(4), "the cache split is carried");
    }
    use std::sync::Arc;

    #[test]
    fn explicit_prompt_cache_markers_follow_bound_and_stable_system_hint() {
        let request_for = |mode, max_breakpoints, system_breakpoint| ChatRequest {
            messages: vec![Message::User {
                content: vec![ContentPart::Text {
                    text: Arc::new("current question".into()),
                }],
            }],
            model: "cache-test-model".into(),
            tools: Some(vec![crate::ToolDefinition {
                name: "lookup".into(),
                description: "look up a record".into(),
                parameters: serde_json::json!({"type":"object"}),
                defer_loading: None,
            }]),
            system: Some("stable system prefix".into()),
            temperature: None,
            top_p: None,
            max_tokens: None,
            response_format: None,
            thinking_budget: None,
            reasoning_effort: None,
            context: crate::ProviderRequestContext {
                wire_policy: Some(Arc::new(crate::ProviderWirePolicy {
                    prompt_cache: ProviderPromptCacheHints {
                        mode,
                        max_breakpoints,
                        system_breakpoint,
                    },
                    ..Default::default()
                })),
                ..Default::default()
            },
        };
        let system_marker = |canonical: &CanonicalRequest| {
            canonical
                .messages
                .iter()
                .find(|message| message.role == CanonicalRole::System)
                .and_then(|message| message.content.last())
                .and_then(|block| block.prompt_cache_breakpoint.clone())
        };

        let two = canonical_request(
            &request_for(crate::PromptCacheMode::ExplicitBreakpoints, 2, true),
            None,
        );
        assert_eq!(
            two.tools[0].cache_control,
            Some(serde_json::json!({"type":"ephemeral"}))
        );
        assert_eq!(
            system_marker(&two),
            Some(serde_json::json!({"mode":"explicit"}))
        );
        assert_eq!(
            two.messages[0].content[0].text.as_deref(),
            Some("stable system prefix")
        );

        let one = canonical_request(
            &request_for(crate::PromptCacheMode::ExplicitBreakpoints, 1, true),
            None,
        );
        assert!(
            one.tools[0].cache_control.is_some(),
            "tools have first priority"
        );
        assert!(
            system_marker(&one).is_none(),
            "system hint stays within the bound"
        );

        let volatile_system = canonical_request(
            &request_for(crate::PromptCacheMode::ExplicitBreakpoints, 2, false),
            None,
        );
        assert!(system_marker(&volatile_system).is_none());

        for mode in [
            crate::PromptCacheMode::None,
            crate::PromptCacheMode::AutomaticPrefix,
        ] {
            let canonical = canonical_request(&request_for(mode, 2, true), None);
            assert!(canonical.tools[0].cache_control.is_none());
            assert!(system_marker(&canonical).is_none());
        }
    }

    #[test]
    fn canonical_request_preserves_semantics_and_drops_private_reasoning_by_default() {
        let request = ChatRequest {
            messages: vec![Message::Assistant {
                content: vec![ContentPart::Reasoning {
                    text: Arc::new("secret".into()),
                    visibility: crate::ReasoningVisibility::Private,
                }],
                tool_calls: vec![],
            }],
            model: "model".into(),
            tools: None,
            system: None,
            temperature: Some(0.2),
            top_p: None,
            max_tokens: Some(64),
            response_format: Some(ResponseFormat::JsonObject),
            thinking_budget: Some(128),
            reasoning_effort: None,
            context: Default::default(),
        };
        let canonical = canonical_request(&request, None);
        assert!(canonical.messages[0].content.is_empty());
        assert_eq!(canonical.max_output_tokens, Some(64));
        let body = encode(&canonical, WireSurface::OpenaiChatCompletions, true).unwrap();
        assert_eq!(body["stream_options"]["include_usage"], true);
        assert!(body["messages"][0]["content"]
            .as_array()
            .is_some_and(Vec::is_empty));
    }

    #[test]
    fn openai_legacy_and_shared_request_paths_match_for_core_contract() {
        let request = ChatRequest {
            messages: vec![Message::User {
                content: vec![ContentPart::Text {
                    text: Arc::new("hello".into()),
                }],
            }],
            model: "gpt-test".into(),
            tools: None,
            system: None,
            temperature: Some(0.3),
            top_p: Some(0.8),
            max_tokens: Some(256),
            response_format: None,
            thinking_budget: None,
            reasoning_effort: None,
            context: Default::default(),
        };
        let legacy = crate::openai::OpenAiProvider::new(crate::openai::OpenAiConfig::default())
            .build_body(&request);
        let shared = encode(
            &canonical_request(&request, None),
            WireSurface::OpenaiChatCompletions,
            true,
        )
        .unwrap();
        assert_eq!(legacy, shared);
    }

    #[test]
    fn production_openai_gateway_builders_keep_transport_specific_body_contracts() {
        let request = ChatRequest {
            messages: vec![Message::User {
                content: vec![ContentPart::Text {
                    text: Arc::new("hello".into()),
                }],
            }],
            model: "deployment-model".into(),
            tools: Some(vec![crate::ToolDefinition {
                name: "read".into(),
                description: "read a file".into(),
                parameters: serde_json::json!({"type":"object","properties":{}}),
                defer_loading: None,
            }]),
            system: None,
            temperature: Some(0.2),
            top_p: Some(0.7),
            max_tokens: Some(300),
            response_format: Some(ResponseFormat::JsonObject),
            thinking_budget: None,
            reasoning_effort: Some("high".into()),
            context: Default::default(),
        };
        let azure = crate::azure::AzureProvider::new("key".into(), "https://example.test".into())
            .build_body(&request)
            .unwrap();
        assert!(azure.get("model").is_none());
        assert_eq!(azure["stream_options"]["include_usage"], true);
        assert!(azure.get("tool_choice").is_none());
        assert_eq!(azure["max_tokens"], 300);
        assert_eq!(azure["temperature"], 0.2);
        assert!(azure.get("response_format").is_none());
        assert!(azure.get("reasoning_effort").is_none());

        let router = crate::openrouter::OpenRouterProvider::new("key".into())
            .build_body(&request)
            .unwrap();
        assert_eq!(router["model"], "deployment-model");
        assert!(router.get("stream_options").is_none());
        assert!(router.get("tool_choice").is_none());
        assert_eq!(router["max_tokens"], 300);
        assert!(router.get("response_format").is_none());
        assert!(router.get("reasoning_effort").is_none());

        let zen = crate::opencode_zen::OpencodeZenProvider::new("key".into())
            .build_body(&request)
            .unwrap();
        assert_eq!(zen["model"], "deployment-model");
        assert!(zen.get("stream_options").is_none());
        assert!(zen.get("tool_choice").is_none());
        assert_eq!(zen["max_tokens"], 300);
        assert!(zen.get("response_format").is_none());
        assert!(zen.get("reasoning_effort").is_none());

        let generic = crate::openai_compatible::OpenAiCompatibleProvider::simple(
            "generic",
            "Generic",
            "key",
            "https://example.test/v1",
        )
        .build_body(&request);
        assert!(generic.get("temperature").is_none());
        assert!(generic.get("top_p").is_none());
        assert!(generic.get("max_tokens").is_none());
        assert!(generic.get("response_format").is_none());
        assert!(generic.get("reasoning_effort").is_none());

        let openscale = crate::openai_compatible::OpenAiCompatibleProvider::simple(
            "openscale",
            "OpenScale",
            "key",
            "https://example.test/v1",
        )
        .build_body(&request);
        assert!(openscale.get("temperature").is_none());
        assert!(openscale.get("top_p").is_none());
        assert!(openscale.get("max_tokens").is_none());
        assert!(openscale.get("response_format").is_none());
        assert_eq!(openscale["reasoning_effort"], "high");

        let mut empty_tools = request.clone();
        empty_tools.tools = Some(Vec::new());
        let openai = crate::openai::OpenAiProvider::new(crate::openai::OpenAiConfig::default())
            .build_body(&empty_tools);
        assert_eq!(openai["tools"], serde_json::json!([]));
        assert_eq!(openai["tool_choice"], "auto");
        let generic = crate::openai_compatible::OpenAiCompatibleProvider::simple(
            "generic",
            "Generic",
            "key",
            "https://example.test/v1",
        )
        .build_body(&empty_tools);
        assert_eq!(generic["tools"], serde_json::json!([]));
        assert!(generic.get("tool_choice").is_none());
    }

    #[test]
    fn malformed_complete_tool_arguments_fail_closed() {
        let event = |event_type, delta: Option<&str>| CanonicalEvent {
            event_type,
            response_id: None,
            model: None,
            index: Some(0),
            delta: delta.map(str::to_string),
            call_id: Some("c".into()),
            name: Some("run".into()),
            arguments: None,
            finish_reason: None,
            usage: None,
            error_type: None,
            error_message: None,
        };
        let mut accumulator = CanonicalToolCallAccumulator::new();
        push_event(
            &mut accumulator,
            &event(CanonicalEventType::ToolCallStart, None),
        )
        .unwrap();
        push_event(
            &mut accumulator,
            &event(CanonicalEventType::ToolCallArgumentsDelta, Some("not-json")),
        )
        .unwrap();
        assert!(push_event(
            &mut accumulator,
            &event(CanonicalEventType::ToolCallStop, None)
        )
        .is_err());
    }

    #[test]
    fn request_bridge_covers_system_image_tool_history_schema_and_policy() {
        let mut request = ChatRequest {
            messages: vec![
                Message::System {
                    content: Arc::new("system".into()),
                },
                Message::User {
                    content: vec![
                        ContentPart::Text {
                            text: Arc::new("inspect".into()),
                        },
                        ContentPart::Image {
                            image_url: crate::ImageUrl {
                                url: Arc::new("data:image/png;base64,AA==".into()),
                            },
                        },
                    ],
                },
                Message::Assistant {
                    content: vec![ContentPart::Reasoning {
                        text: Arc::new("private".into()),
                        visibility: crate::ReasoningVisibility::Private,
                    }],
                    tool_calls: vec![ToolCall {
                        id: Arc::new("call-1".into()),
                        name: Arc::new("shell".into()),
                        arguments: serde_json::json!({"cmd":"pwd"}),
                    }],
                },
                Message::Tool {
                    tool_call_id: Arc::new("call-1".into()),
                    content: Arc::new("/tmp".into()),
                },
            ],
            model: "model".into(),
            tools: Some(vec![crate::ToolDefinition {
                name: "shell".into(),
                description: "run shell".into(),
                parameters: serde_json::json!({"type":"object","properties":{"cmd":{"type":"string"}}}),
                defer_loading: Some(true),
            }]),
            system: None,
            temperature: None,
            top_p: None,
            max_tokens: Some(512),
            response_format: Some(ResponseFormat::JsonSchema {
                name: "answer".into(),
                schema: serde_json::json!({"type":"object"}),
                strict: true,
            }),
            thinking_budget: None,
            reasoning_effort: None,
            context: Default::default(),
        };
        request.context.wire_policy = Some(std::sync::Arc::new(crate::ProviderWirePolicy {
            allow_private_reasoning_round_trip: true,
            ..Default::default()
        }));
        let canonical = canonical_request(&request, Some(&ToolChoice::Specific("shell".into())));
        assert_eq!(canonical.messages.len(), 4);
        assert_eq!(
            canonical.messages[1].content[1]
                .media
                .as_ref()
                .unwrap()
                .media_type
                .as_deref(),
            Some("image/png")
        );
        assert_eq!(
            canonical.messages[2].content[0].kind,
            CanonicalBlockKind::Reasoning
        );
        assert_eq!(
            canonical.messages[2].content[1].kind,
            CanonicalBlockKind::ToolCall
        );
        assert_eq!(
            canonical.messages[3].tool_call_id.as_deref(),
            Some("call-1")
        );
        assert_eq!(canonical.tools[0].defer_loading, Some(true));
        let encoded = encode(&canonical, WireSurface::OpenaiChatCompletions, true).unwrap();
        assert_eq!(encoded["tool_choice"]["function"]["name"], "shell");
        assert_eq!(encoded["response_format"]["type"], "json_schema");
        assert_eq!(encoded["max_tokens"], 512);
        let google = encode(&canonical, WireSurface::GeminiGenerateContent, false).unwrap();
        assert!(
            google.to_string().contains("AA=="),
            "Gemini image payload missing: {google}"
        );
    }

    /// Request with one tool and an explicit `wire_policy.tool_choice`, the
    /// only way a Responses caller can reach a non-auto selection.
    fn tool_choice_request(tool_choice: &str) -> ChatRequest {
        let mut request = ChatRequest {
            messages: vec![Message::User {
                content: vec![ContentPart::Text {
                    text: Arc::new("hello".into()),
                }],
            }],
            model: "gpt-test".into(),
            tools: Some(vec![crate::ToolDefinition {
                name: "shell".into(),
                description: "run shell".into(),
                parameters: serde_json::json!({"type":"object","properties":{}}),
                defer_loading: None,
            }]),
            system: None,
            temperature: None,
            top_p: None,
            max_tokens: Some(64),
            response_format: None,
            thinking_budget: None,
            reasoning_effort: None,
            context: Default::default(),
        };
        request.context.wire_policy = Some(Arc::new(crate::ProviderWirePolicy {
            tool_choice: Some(tool_choice.to_string()),
            ..Default::default()
        }));
        request
    }

    #[test]
    fn responses_surface_drops_a_tool_choice_the_opencode_gateway_rejects() {
        let body = encode_openai_responses(&tool_choice_request("required"), false).unwrap();
        // The gateway 400s on anything but "auto", so the key must be absent
        // rather than forwarded.
        assert!(body.get("tool_choice").is_none());
        // The clamp is scoped to the selection, not to the tool collection.
        assert_eq!(body["tools"][0]["name"], "shell");
    }

    #[test]
    fn responses_surface_keeps_the_one_tool_choice_the_gateway_accepts() {
        let body = encode_openai_responses(&tool_choice_request("auto"), false).unwrap();
        // Pins that the clamp does not over-remove the accepted value.
        assert_eq!(body["tool_choice"], "auto");
    }

    #[test]
    fn chat_surface_still_honours_a_non_auto_wire_policy_tool_choice() {
        let body = encode_openai_chat(&tool_choice_request("required"), None, false).unwrap();
        // Chat Completions accepts `required`; the Responses clamp must not
        // leak across surfaces.
        assert_eq!(body["tool_choice"], "required");
    }

    #[test]
    fn responses_surface_omits_tool_choice_without_a_tools_field() {
        let mut request = tool_choice_request("required");
        request.tools = None;
        let body = encode_openai_responses(&request, false).unwrap();
        assert!(body.get("tool_choice").is_none());
    }

    #[test]
    fn anthropic_and_gemini_surface_projection_is_structural_and_provider_native() {
        let request = ChatRequest {
            messages: vec![
                Message::System {
                    content: Arc::new("system instruction".into()),
                },
                Message::User {
                    content: vec![ContentPart::Text {
                        text: Arc::new("hello".into()),
                    }],
                },
            ],
            model: "model".into(),
            tools: None,
            system: None,
            temperature: None,
            top_p: None,
            max_tokens: Some(64),
            response_format: None,
            thinking_budget: None,
            reasoning_effort: None,
            context: Default::default(),
        };
        let canonical = canonical_request(&request, None);
        let anthropic = encode(&canonical, WireSurface::AnthropicMessages, false).unwrap();
        assert_eq!(anthropic["system"], "system instruction");
        assert_eq!(anthropic["messages"][0]["role"], "user");
        let gemini = encode(&canonical, WireSurface::GeminiGenerateContent, false).unwrap();
        assert!(gemini.get("contents").is_some());
        assert!(gemini.get("systemInstruction").is_some());
    }

    /// Byte-exact shape OpenCode Go returns on its Chat surface for `glm-5.3`
    /// narrating (`reasoning_content`) and then calling one tool.
    ///
    /// Captured live from `https://opencode.ai/zen/go/v1/chat/completions`.
    /// The dialect is ordinary OpenAI Chat: the opening fragment carries
    /// `index` + `id` + `name` + an empty `arguments` string, continuation
    /// fragments carry `index` + `arguments` only, and the turn ends on
    /// `finish_reason` with an empty `delta`.
    const OPENCODE_GO_CHAT_NARRATE_THEN_ACT: &str = concat!(
        "data: {\"id\":\"chatcmpl-b63ecc93\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"finish_reason\":null,\"delta\":{\"role\":\"assistant\"}}]}\n\n",
        "data: {\"id\":\"chatcmpl-b63ecc93\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"finish_reason\":null,\"delta\":{\"reasoning_content\":\"I'll use the tool.\"}}]}\n\n",
        "data: {\"id\":\"chatcmpl-b63ecc93\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"finish_reason\":null,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"chatcmpl-tool-973edb93891824d4\",\"type\":\"function\",\"function\":{\"name\":\"get_weather\",\"arguments\":\"\"}}]}}]}\n\n",
        "data: {\"id\":\"chatcmpl-b63ecc93\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"finish_reason\":null,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"city\\\": \\\"\"}}]}}]}\n\n",
        "data: {\"id\":\"chatcmpl-b63ecc93\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"finish_reason\":null,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"Paris\"}}]}}]}\n\n",
        "data: {\"id\":\"chatcmpl-b63ecc93\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"finish_reason\":null,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"}\"}}]}}]}\n\n",
        "data: {\"id\":\"chatcmpl-b63ecc93\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"finish_reason\":\"tool_calls\",\"delta\":{}}]}\n\n",
        "data: [DONE]\n\n",
    );

    #[test]
    fn opencode_go_chat_tool_call_survives_the_real_dialect() {
        let mut decoder =
            SharedStreamDecoder::new(eggpool_wire::codec::StreamAdapterKind::OpenaiChatSse);
        let mut output = decoder
            .push(OPENCODE_GO_CHAT_NARRATE_THEN_ACT.as_bytes())
            .expect("a textbook Chat tool-call stream must decode");
        output.extend(decoder.finish().expect("finish"));

        let call = output
            .iter()
            .find_map(|event| match event {
                ChatEvent::ToolCall(call) => Some(call),
                _ => None,
            })
            .expect("the tool call must survive to a ToolCall event");
        assert_eq!(call.name.as_str(), "get_weather");
        assert_eq!(call.arguments["city"], "Paris");
    }

    /// Byte-exact shape OpenCode Go returns on its Chat surface for
    /// `mimo-v2.5-pro`: every continuation fragment repeats `"id": ""` and
    /// `"name": ""` as **empty strings** rather than omitting them.
    ///
    /// Captured live. An empty string is present-but-empty, so a decoder that
    /// tests `is_some()` treats each continuation as a fresh tool-call start
    /// carrying no usable identity, and the accumulator rejects the turn.
    const OPENCODE_GO_CHAT_EMPTY_ID_CONTINUATIONS: &str = concat!(
        "data: {\"id\":\"c1\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"finish_reason\":null,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_8495c783195f4e03930ac8b0\",\"type\":\"function\",\"function\":{\"name\":\"get_weather\",\"arguments\":\"\"}}]}}]}\n\n",
        "data: {\"id\":\"c1\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"finish_reason\":null,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"\",\"type\":\"function\",\"function\":{\"name\":\"\",\"arguments\":\"{\\\"city\\\": \"}}]}}]}\n\n",
        "data: {\"id\":\"c1\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"finish_reason\":null,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"\",\"type\":\"function\",\"function\":{\"name\":\"\",\"arguments\":\"\\\"Paris\"}}]}}]}\n\n",
        "data: {\"id\":\"c1\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"finish_reason\":null,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"\",\"type\":\"function\",\"function\":{\"name\":\"\",\"arguments\":\"\\\"\"}}]}}]}\n\n",
        "data: {\"id\":\"c1\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"finish_reason\":null,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"\",\"type\":\"function\",\"function\":{\"name\":\"\",\"arguments\":\"}\"}}]}}]}\n\n",
        "data: {\"id\":\"c1\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"finish_reason\":\"tool_calls\",\"delta\":{}}]}\n\n",
        "data: [DONE]\n\n",
    );

    #[test]
    fn opencode_go_chat_empty_id_continuations_still_decode_as_one_call() {
        let mut decoder =
            SharedStreamDecoder::new(eggpool_wire::codec::StreamAdapterKind::OpenaiChatSse);
        let mut output = decoder
            .push(OPENCODE_GO_CHAT_EMPTY_ID_CONTINUATIONS.as_bytes())
            .expect("empty-string id/name continuations are a dialect, not corruption");
        output.extend(decoder.finish().expect("finish"));

        let call = output
            .iter()
            .find_map(|event| match event {
                ChatEvent::ToolCall(call) => Some(call),
                _ => None,
            })
            .expect("the tool call must survive to a ToolCall event");
        assert_eq!(call.name.as_str(), "get_weather");
        assert_eq!(call.arguments["city"], "Paris");
    }

    /// A Chat upstream that omits `index` entirely: the opening fragment
    /// carries only a function name, and continuations carry only arguments.
    ///
    /// With no index and no id the shared accumulator cannot key the
    /// fragments at all and answers `tool call has no stable identity`.
    #[test]
    fn opencode_go_chat_fragments_without_index_or_id_still_resolve() {
        let bytes = concat!(
            "data: {\"id\":\"c2\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"finish_reason\":null,\"delta\":{\"tool_calls\":[{\"function\":{\"name\":\"get_weather\",\"arguments\":\"\"}}]}}]}\n\n",
            "data: {\"id\":\"c2\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"finish_reason\":null,\"delta\":{\"tool_calls\":[{\"function\":{\"arguments\":\"{\\\"city\\\": \\\"Paris\\\"}\"}}]}}]}\n\n",
            "data: {\"id\":\"c2\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"finish_reason\":\"tool_calls\",\"delta\":{}}]}\n\n",
            "data: [DONE]\n\n",
        );
        let mut decoder =
            SharedStreamDecoder::new(eggpool_wire::codec::StreamAdapterKind::OpenaiChatSse);
        let mut output = decoder
            .push(bytes.as_bytes())
            .expect("a single identity-less tool call is unambiguous and must decode");
        output.extend(decoder.finish().expect("finish"));

        let call = output
            .iter()
            .find_map(|event| match event {
                ChatEvent::ToolCall(call) => Some(call),
                _ => None,
            })
            .expect("the tool call must survive to a ToolCall event");
        assert_eq!(call.name.as_str(), "get_weather");
        assert_eq!(call.arguments["city"], "Paris");
    }

    /// Two calls in flight with an unkeyed fragment is ambiguous: the fragment
    /// cannot be attributed, so it must fail closed rather than merge one
    /// call's arguments into the other.
    #[test]
    fn opencode_go_chat_ambiguous_identity_less_fragment_still_fails_closed() {
        let bytes = concat!(
            "data: {\"id\":\"c3\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"finish_reason\":null,\"delta\":{\"tool_calls\":[{\"function\":{\"name\":\"one\",\"arguments\":\"\"}}]}}]}\n\n",
            "data: {\"id\":\"c3\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"finish_reason\":null,\"delta\":{\"tool_calls\":[{\"function\":{\"name\":\"two\",\"arguments\":\"\"}}]}}]}\n\n",
            "data: {\"id\":\"c3\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"finish_reason\":null,\"delta\":{\"tool_calls\":[{\"function\":{\"arguments\":\"{}\"}}]}}]}\n\n",
            "data: {\"id\":\"c3\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"finish_reason\":\"tool_calls\",\"delta\":{}}]}\n\n",
            "data: [DONE]\n\n",
        );
        let mut decoder =
            SharedStreamDecoder::new(eggpool_wire::codec::StreamAdapterKind::OpenaiChatSse);
        assert!(
            decoder.push(bytes.as_bytes()).is_err(),
            "an unkeyed fragment between two open calls must fail closed, not misattribute"
        );
    }

    #[test]
    fn interleaved_complete_tool_calls_are_emitted_only_after_their_stop() {
        let event =
            |event_type, index, id: &str, name: Option<&str>, delta: Option<&str>| CanonicalEvent {
                event_type,
                response_id: None,
                model: None,
                index: Some(index),
                delta: delta.map(str::to_string),
                call_id: Some(id.into()),
                name: name.map(str::to_string),
                arguments: None,
                finish_reason: None,
                usage: None,
                error_type: None,
                error_message: None,
            };
        let mut accumulator = CanonicalToolCallAccumulator::new();
        for call in [
            event(CanonicalEventType::ToolCallStart, 0, "a", Some("one"), None),
            event(CanonicalEventType::ToolCallStart, 1, "b", Some("two"), None),
            event(
                CanonicalEventType::ToolCallArgumentsDelta,
                0,
                "a",
                None,
                Some("{"),
            ),
            event(
                CanonicalEventType::ToolCallArgumentsDelta,
                1,
                "b",
                None,
                Some("{}"),
            ),
            event(
                CanonicalEventType::ToolCallArgumentsDelta,
                0,
                "a",
                None,
                Some("}"),
            ),
        ] {
            assert!(push_event(&mut accumulator, &call).unwrap().is_empty());
        }
        let first = push_event(
            &mut accumulator,
            &event(CanonicalEventType::ToolCallStop, 1, "b", None, None),
        )
        .unwrap();
        assert!(matches!(&first[0], ChatEvent::ToolCall(call) if call.id.as_str() == "b"));
        let second = push_event(
            &mut accumulator,
            &event(CanonicalEventType::ToolCallStop, 0, "a", None, None),
        )
        .unwrap();
        assert!(matches!(&second[0], ChatEvent::ToolCall(call) if call.id.as_str() == "a"));
    }

    #[test]
    fn usage_counters_map_without_integer_wraparound() {
        let usage = eggpool_wire::ir::CanonicalUsage {
            input_tokens: Some(u64::MAX),
            output_tokens: Some(7),
            total_tokens: Some(10),
            cached_input_tokens: Some(3),
            cache_read_input_tokens: Some(3),
            cache_creation_input_tokens: None,
            cache_write_input_tokens: None,
            reasoning_tokens: Some(2),
            cache_counter_status: eggpool_wire::ir::CacheCounterStatus::Reported,
        };
        let mapped = token_usage(&usage, Some(1_250_000));
        assert_eq!(mapped.input_tokens, usize::MAX);
        assert_eq!(mapped.output_tokens, 7);
        assert_eq!(mapped.total_tokens, 10);
        assert_eq!(mapped.cached_tokens, Some(3));
        assert_eq!(mapped.reasoning_tokens, 2);
        assert_eq!(mapped.provider_allowance_micros, Some(1_250_000));
    }

    #[test]
    fn cache_write_usage_preserves_missing_zero_and_ambiguous_counts() {
        let usage_for = |creation, write, status| eggpool_wire::ir::CanonicalUsage {
            input_tokens: Some(100),
            output_tokens: Some(5),
            total_tokens: Some(105),
            cached_input_tokens: None,
            cache_read_input_tokens: None,
            cache_creation_input_tokens: creation,
            cache_write_input_tokens: write,
            reasoning_tokens: None,
            cache_counter_status: status,
        };
        let reported = eggpool_wire::ir::CacheCounterStatus::Reported;

        assert_eq!(
            token_usage(&usage_for(None, None, reported), None).cache_write_tokens,
            None
        );
        assert_eq!(
            token_usage(&usage_for(Some(0), None, reported), None).cache_write_tokens,
            Some(0),
            "creation-only zero is still a reported count"
        );
        assert_eq!(
            token_usage(&usage_for(None, Some(0), reported), None).cache_write_tokens,
            Some(0)
        );
        assert_eq!(
            token_usage(&usage_for(Some(17), None, reported), None).cache_write_tokens,
            Some(17)
        );
        assert_eq!(
            token_usage(&usage_for(None, Some(17), reported), None).cache_write_tokens,
            Some(17)
        );
        assert_eq!(
            token_usage(&usage_for(Some(17), Some(17), reported), None).cache_write_tokens,
            Some(17),
            "equal creation and write counters represent one count"
        );
        assert_eq!(
            token_usage(&usage_for(Some(0), Some(0), reported), None).cache_write_tokens,
            Some(0),
            "equal zero counters preserve reported zero"
        );
        assert_eq!(
            token_usage(&usage_for(Some(12), Some(17), reported), None).cache_write_tokens,
            None,
            "distinct creation and write counters are ambiguous without an adapter contract"
        );
        assert_eq!(
            token_usage(
                &usage_for(
                    None,
                    Some(17),
                    eggpool_wire::ir::CacheCounterStatus::NotReported
                ),
                None
            )
            .cache_write_tokens,
            None
        );
    }

    /// Byte-exact shape OpenCode Go returns on its Anthropic-compatible
    /// `/messages` surface when a model narrates and then calls a tool:
    /// a text block closes before the tool block opens.
    ///
    /// A text block's `content_block_stop` carries no tool identity and must
    /// not reach the shared accumulator; doing so would latch `terminal` before
    /// a later tool call in the same turn.
    const OPENCODE_GO_ANTHROPIC_NARRATE_THEN_ACT: &str = concat!(
        "event: message_start\n",
        "data: {\"type\":\"message_start\",\"message\":{\"id\":\"m1\",\"type\":\"message\",",
        "\"role\":\"assistant\",\"stop_reason\":null,\"content\":[],\"usage\":",
        "{\"input_tokens\":264,\"output_tokens\":0}}}\n\n",
        "event: content_block_start\n",
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":",
        "{\"type\":\"text\",\"text\":\"\"}}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":",
        "{\"type\":\"text_delta\",\"text\":\"I'll check that.\"}}\n\n",
        "event: content_block_stop\n",
        "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "event: content_block_start\n",
        "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":",
        "{\"type\":\"tool_use\",\"id\":\"call_1\",\"name\":\"get_weather\",\"input\":{}}}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":",
        "{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"city\\\": \\\"Paris\\\"}\"}}\n\n",
        "event: content_block_stop\n",
        "data: {\"type\":\"content_block_stop\",\"index\":1}\n\n",
        "event: message_delta\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":",
        "{\"input_tokens\":264,\"output_tokens\":36}}\n\n",
        "event: message_stop\n",
        "data: {\"type\":\"message_stop\"}\n\n",
    );

    #[test]
    fn anthropic_text_block_closing_before_a_tool_call_does_not_fail_the_turn() {
        let mut decoder =
            SharedStreamDecoder::new(eggpool_wire::codec::StreamAdapterKind::AnthropicMessagesSse);
        let mut output = decoder
            .push(OPENCODE_GO_ANTHROPIC_NARRATE_THEN_ACT.as_bytes())
            .unwrap();
        output.extend(decoder.finish().unwrap());

        assert!(
            output
                .iter()
                .any(|event| matches!(event, ChatEvent::TextDelta(_))),
            "narration must still reach the turn: {output:?}"
        );
        let call = output
            .iter()
            .find_map(|event| match event {
                ChatEvent::ToolCall(call) => Some(call),
                _ => None,
            })
            .expect("tool call survives a preceding text block");
        assert_eq!(call.name.as_str(), "get_weather");
        assert_eq!(call.arguments["city"], "Paris");
        assert!(
            matches!(output.last(), Some(ChatEvent::Finish { .. })),
            "turn must still terminate: {output:?}"
        );
    }

    #[test]
    fn anthropic_text_block_then_tool_call_is_chunk_boundary_independent() {
        let bytes = OPENCODE_GO_ANTHROPIC_NARRATE_THEN_ACT.as_bytes();
        let mut expected: Option<Vec<String>> = None;
        for split in eggpool_wire::sse_split_points(bytes.len()) {
            let mut decoder = SharedStreamDecoder::new(
                eggpool_wire::codec::StreamAdapterKind::AnthropicMessagesSse,
            );
            let mut output = decoder.push(&bytes[..split]).unwrap();
            output.extend(decoder.push(&bytes[split..]).unwrap());
            output.extend(decoder.finish().unwrap());
            let rendered: Vec<_> = output.iter().map(|event| format!("{event:?}")).collect();
            if let Some(previous) = &expected {
                assert_eq!(previous, &rendered);
            } else {
                expected = Some(rendered);
            }
        }
    }

    #[test]
    fn upstream_openai_stream_conformance_is_chunk_boundary_independent() {
        let vector = eggpool_wire::stream_conformance_vectors()
            .into_iter()
            .find(|vector| vector.name == "chat_success")
            .expect("upstream OpenAI success vector");
        let mut expected: Option<Vec<String>> = None;
        for split in eggpool_wire::sse_split_points(vector.bytes.len()) {
            let mut decoder = SharedStreamDecoder::new(vector.adapter);
            let mut output = decoder.push(&vector.bytes[..split]).unwrap();
            output.extend(decoder.push(&vector.bytes[split..]).unwrap());
            output.extend(decoder.finish().unwrap());
            let rendered: Vec<_> = output.iter().map(|event| format!("{event:?}")).collect();
            if let Some(previous) = &expected {
                assert_eq!(previous, &rendered);
            } else {
                expected = Some(rendered);
            }
        }
        assert!(expected
            .unwrap()
            .iter()
            .any(|event| event.contains("TextDelta")));
    }

    #[tokio::test]
    async fn production_openai_stream_adapter_flushes_terminal_event_at_eof() {
        use futures_util::StreamExt;

        let vector = eggpool_wire::stream_conformance_vectors()
            .into_iter()
            .find(|vector| vector.name == "chat_success")
            .expect("upstream OpenAI success vector");
        let stream = futures_util::stream::iter([Ok::<_, std::io::Error>(vector.bytes)]);
        let output: Vec<_> = openai_chat_stream(stream, None).collect().await;
        assert!(output.iter().all(Result::is_ok));
        assert!(matches!(output.last(), Some(Ok(ChatEvent::Finish { .. }))));
    }

    #[tokio::test]
    async fn buffered_tool_call_argument_deltas_emit_stream_activity_before_the_tool_call() {
        let text = OPENCODE_GO_CHAT_NARRATE_THEN_ACT;
        let tool_call_at = text
            .find("\"tool_calls\"")
            .expect("the captured stream carries a tool call");
        let line_start = text[..tool_call_at]
            .rfind("\ndata: ")
            .map(|index| index + 1)
            .expect("the tool-call frame starts with an SSE data prefix");
        let suffix = &text.as_bytes()[line_start..];
        let split = suffix.len() / 2;
        let stream = futures_util::stream::iter([
            Ok::<_, std::io::Error>(suffix[..split].to_vec()),
            Ok(suffix[split..].to_vec()),
        ]);
        let output: Vec<_> = openai_chat_stream(stream, None).collect().await;
        let events: Vec<_> = output
            .into_iter()
            .map(|event| event.expect("buffered fragments must not surface an error"))
            .collect();
        let activity = events
            .iter()
            .position(|event| matches!(event, ChatEvent::StreamActivity))
            .expect("buffered tool-call fragments must emit stream activity");
        let completed = events
            .iter()
            .position(|event| matches!(event, ChatEvent::ToolCall(_)))
            .expect("the tool call must complete once its stop arrives");
        assert!(
            activity < completed,
            "activity must precede the completed tool call: {events:?}"
        );
        let call = events
            .iter()
            .find_map(|event| match event {
                ChatEvent::ToolCall(call) => Some(call),
                _ => None,
            })
            .expect("one completed tool call");
        assert_eq!(call.name.as_str(), "get_weather");
        assert_eq!(call.arguments["city"], "Paris");
    }

    #[tokio::test]
    async fn filtered_private_reasoning_emits_stream_activity_without_reasoning_delta() {
        let bytes = concat!(
            "data: {\"id\":\"r1\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"finish_reason\":null,\"delta\":{\"reasoning_content\":\"private thought\"}}]}\n\n",
            "data: [DONE]\n\n",
        );
        let policy = std::sync::Arc::new(crate::ProviderWirePolicy {
            include_reasoning_content: false,
            ..Default::default()
        });
        let stream = futures_util::stream::iter([Ok::<_, std::io::Error>(bytes)]);
        let output: Vec<_> = openai_chat_stream(stream, Some(policy)).collect().await;
        let events: Vec<_> = output
            .into_iter()
            .map(|event| event.expect("a filtered delta is not an error"))
            .collect();
        assert!(
            events
                .iter()
                .all(|event| !matches!(event, ChatEvent::ReasoningDelta(_))),
            "private reasoning must not reach the turn: {events:?}"
        );
        assert!(
            events
                .iter()
                .any(|event| matches!(event, ChatEvent::StreamActivity)),
            "a filtered chunk is still a liveness signal: {events:?}"
        );
    }

    #[test]
    fn successful_upstream_family_vectors_decode_through_codegg_bridge() {
        for vector in eggpool_wire::stream_conformance_vectors()
            .into_iter()
            .filter(|vector| {
                vector.expected == eggpool_wire::stream::StreamTerminalOutcome::Success
                    && !vector.expect_parser_errors
            })
        {
            let mut decoder = SharedStreamDecoder::new(vector.adapter);
            let mut output = decoder
                .push(vector.bytes)
                .unwrap_or_else(|error| panic!("{} failed in push: {error}", vector.name));
            output.extend(
                decoder
                    .finish()
                    .unwrap_or_else(|error| panic!("{} failed at EOF: {error}", vector.name)),
            );
            assert!(
                !output.is_empty(),
                "{} emitted no CodeGG events",
                vector.name
            );
            if vector.name == "chat_success" {
                let Some(ChatEvent::Finish { usage, .. }) = output.last() else {
                    panic!("OpenAI success vector did not finish");
                };
                assert_eq!(usage.input_tokens, 2);
                assert_eq!(usage.output_tokens, 3);
                assert_eq!(usage.total_tokens, 5);
            }
        }
    }

    #[test]
    fn canonical_provider_error_event_is_a_retryable_stream_failure() {
        let vector = eggpool_wire::stream_conformance_vectors()
            .into_iter()
            .find(|vector| vector.name == "chat_provider_error")
            .expect("upstream provider error conformance vector");
        let mut decoder = SharedStreamDecoder::new(vector.adapter);
        let error = decoder
            .push(vector.bytes)
            .expect_err("provider error event fails the stream");
        assert!(
            matches!(&error, ProviderError::Stream(message) if message == "provider stream reported an error"),
            "unexpected error variant: {error:?}"
        );
        assert!(
            error.is_retryable(),
            "stream interruption must be transient"
        );
        assert_eq!(error.error_class(), "stream_interrupted");
    }

    #[test]
    fn upstream_provider_error_and_eof_vectors_remain_failures() {
        let vectors = eggpool_wire::stream_conformance_vectors();
        let provider_error = vectors
            .iter()
            .find(|vector| vector.name == "chat_provider_error")
            .unwrap();
        let mut decoder = SharedStreamDecoder::new(provider_error.adapter);
        assert!(decoder.push(provider_error.bytes).is_err());

        let eof = vectors
            .iter()
            .find(|vector| vector.name == "chat_eof_before_body")
            .unwrap();
        let mut decoder = SharedStreamDecoder::new(eof.adapter);
        assert!(decoder.push(eof.bytes).unwrap().is_empty());
        assert!(decoder.finish().is_err());

        let post_terminal = vectors
            .iter()
            .find(|vector| vector.name == "chat_post_terminal_data")
            .unwrap();
        let mut decoder = SharedStreamDecoder::new(post_terminal.adapter);
        decoder.push(post_terminal.bytes).unwrap();
        assert!(decoder.finish().is_err());
    }

    // ── Reasoning intent fidelity ───────────────────────────────────────────

    /// A request carrying one reasoning state, with the concrete selection
    /// spelled out separately so each intent can be built in isolation.
    fn reasoning_request(
        control: ReasoningControl,
        reasoning_effort: Option<&str>,
        thinking_budget: Option<usize>,
    ) -> ChatRequest {
        ChatRequest {
            messages: vec![Message::User {
                content: vec![ContentPart::Text {
                    text: Arc::new("hello".into()),
                }],
            }],
            model: "test-model".into(),
            tools: None,
            system: None,
            temperature: None,
            top_p: None,
            max_tokens: None,
            response_format: None,
            thinking_budget,
            reasoning_effort: reasoning_effort.map(|label| label.to_string()),
            context: crate::ProviderRequestContext {
                reasoning: control,
                ..Default::default()
            },
        }
    }

    /// The wire surfaces CodeGG encodes. Every one of them is exercised
    /// below: a surface that cannot express a dimension must emit no
    /// reasoning field at all, and saying so is part of the contract.
    const REASONING_SURFACES: [WireSurface; 4] = [
        WireSurface::OpenaiChatCompletions,
        WireSurface::OpenaiResponses,
        WireSurface::AnthropicMessages,
        WireSurface::GeminiGenerateContent,
    ];

    /// The reasoning content an encoded body carries for one surface, or
    /// `None` when the surface cannot express that dimension and therefore
    /// emits no reasoning field at all.
    fn encoded_reasoning(body: &Value, surface: WireSurface) -> Option<Value> {
        match surface {
            WireSurface::OpenaiChatCompletions => body.get("reasoning_effort").cloned(),
            WireSurface::OpenaiResponses => body.get("reasoning").cloned(),
            WireSurface::AnthropicMessages => body.get("thinking").cloned(),
            WireSurface::GeminiGenerateContent => body
                .get("generationConfig")
                .and_then(|config| config.get("thinkingConfig"))
                .cloned(),
            _ => None,
        }
    }

    /// Every key anywhere in the encoded body whose name looks reasoning-related.
    ///
    /// [`encoded_reasoning`] reads one exact path per surface, so a
    /// differently-spelled reasoning field would be reported as "this surface
    /// cannot express it" and the fixture would still pass. This walk turns
    /// "the surface emitted no reasoning content at all" into an assertion
    /// about the whole body rather than about one path.
    fn reasoning_keys(value: &Value) -> Vec<String> {
        fn walk(value: &Value, path: &str, found: &mut Vec<String>) {
            match value {
                Value::Object(map) => {
                    for (key, child) in map {
                        let child_path = if path.is_empty() {
                            key.clone()
                        } else {
                            format!("{path}.{key}")
                        };
                        let lowered = key.to_ascii_lowercase();
                        if lowered.contains("reason")
                            || lowered.contains("think")
                            || lowered.contains("effort")
                            || lowered.contains("budget")
                        {
                            found.push(child_path.clone());
                        }
                        walk(child, &child_path, found);
                    }
                }
                Value::Array(items) => {
                    for (index, item) in items.iter().enumerate() {
                        walk(item, &format!("{path}[{index}]"), found);
                    }
                }
                _ => {}
            }
        }
        let mut found = Vec::new();
        walk(value, "", &mut found);
        found
    }

    /// Encode one request through the production encoder for `surface`.
    fn encode_for_surface(request: &ChatRequest, surface: WireSurface) -> Value {
        match surface {
            WireSurface::OpenaiChatCompletions => encode_openai_chat(request, None, false).unwrap(),
            WireSurface::OpenaiResponses => encode_openai_responses(request, false).unwrap(),
            WireSurface::AnthropicMessages => encode_anthropic_messages(request).unwrap(),
            WireSurface::GeminiGenerateContent => {
                encode(&canonical_request(request, None), surface, false).unwrap()
            }
            _ => panic!("no production encoder for {surface:?}"),
        }
    }

    #[test]
    fn no_preference_and_explicit_disable_are_different_kernel_intents() {
        let unspecified = reasoning_intent(&reasoning_request(
            ReasoningControl::Unspecified,
            None,
            None,
        ));
        let disabled = reasoning_intent(&reasoning_request(ReasoningControl::Disabled, None, None));

        assert_ne!(
            unspecified, disabled,
            "no preference and an explicit disable must not collapse into one intent"
        );
        assert_eq!(
            unspecified,
            eggpool_wire::ir::ReasoningIntent::default(),
            "no preference is the kernel's unspecified intent"
        );
        assert_eq!(
            disabled,
            eggpool_wire::ir::ReasoningIntent::disabled(),
            "the explicit disable must be the kernel's own constructor, not a literal"
        );
        assert_eq!(disabled.requested, Some(false));
        assert!(disabled.explicit_disable);
    }

    #[test]
    fn effort_label_and_budget_reach_the_kernel_intent_verbatim() {
        let effort = reasoning_intent(&reasoning_request(
            ReasoningControl::Unspecified,
            Some("xhigh"),
            None,
        ));
        assert_eq!(effort.requested, Some(true));
        assert_eq!(effort.mode, ReasoningMode::Effort);
        assert_eq!(effort.effort.as_deref(), Some("xhigh"));
        assert_eq!(
            effort.budget_tokens, None,
            "an effort selection must not become a budget"
        );

        let budget = reasoning_intent(&reasoning_request(
            ReasoningControl::Unspecified,
            None,
            Some(2048),
        ));
        assert_eq!(budget.requested, Some(true));
        assert_eq!(budget.mode, ReasoningMode::FixedBudget);
        assert_eq!(budget.budget_tokens, Some(2048));
        assert_eq!(
            budget.effort, None,
            "a budget selection must not become an effort label"
        );
    }

    #[test]
    fn binary_thinking_on_maps_to_the_adaptive_kernel_intent() {
        let enabled = reasoning_intent(&reasoning_request(ReasoningControl::Enabled, None, None));
        assert_eq!(enabled.requested, Some(true));
        assert_eq!(enabled.mode, ReasoningMode::Adaptive);
        assert_eq!(enabled.effort, None);
        assert_eq!(enabled.budget_tokens, None);
    }

    #[test]
    fn reasoning_intent_encodes_a_per_surface_fixture() {
        // surface order: OpenAI Chat Completions, OpenAI Responses,
        // Anthropic Messages, Gemini GenerateContent.
        let cases: [(&str, ChatRequest, [Option<Value>; 4]); 5] = [
            (
                "no preference",
                reasoning_request(ReasoningControl::Unspecified, None, None),
                [None, None, None, None],
            ),
            (
                "explicit disable",
                reasoning_request(ReasoningControl::Disabled, None, None),
                [
                    Some(serde_json::json!("none")),
                    Some(serde_json::json!({"effort": "none"})),
                    Some(serde_json::json!({"type": "disabled"})),
                    Some(serde_json::json!({"thinkingBudget": 0})),
                ],
            ),
            (
                "effort label",
                reasoning_request(ReasoningControl::Unspecified, Some("xhigh"), None),
                [
                    Some(serde_json::json!("xhigh")),
                    Some(serde_json::json!({"effort": "xhigh"})),
                    None,
                    None,
                ],
            ),
            (
                "fixed budget",
                reasoning_request(ReasoningControl::Unspecified, None, Some(2048)),
                [
                    None,
                    None,
                    Some(serde_json::json!({"type": "enabled", "budget_tokens": 2048})),
                    Some(serde_json::json!({"thinkingBudget": 2048})),
                ],
            ),
            (
                "thinking on, no depth",
                reasoning_request(ReasoningControl::Enabled, None, None),
                [
                    None,
                    None,
                    Some(serde_json::json!({"type": "adaptive"})),
                    None,
                ],
            ),
        ];

        for (name, request, expected) in cases {
            for (surface, expectation) in REASONING_SURFACES.iter().zip(expected.iter()) {
                let body = encode_for_surface(&request, *surface);
                assert_eq!(
                    encoded_reasoning(&body, *surface),
                    *expectation,
                    "{name} on {surface:?} encoded {body}"
                );
                if expectation.is_none() {
                    // The surface cannot express this dimension, so it must
                    // emit no reasoning content at all — not a differently
                    // spelled field somewhere else in the body.
                    let keys = reasoning_keys(&body);
                    assert!(
                        keys.is_empty(),
                        "{name} on {surface:?} is recorded as inexpressible but the \
                         body carries reasoning content at {keys:?}: {body}"
                    );
                }
            }
        }
    }

    #[test]
    fn no_reasoning_preference_encodes_no_reasoning_field_on_any_surface() {
        // The baseline: a request that expresses no preference carries the
        // kernel's unspecified intent, so every surface keeps its own default
        // and the body is byte-identical to the pre-milestone encoding.
        let request = reasoning_request(ReasoningControl::Unspecified, None, None);
        assert_eq!(
            canonical_request(&request, None).reasoning,
            eggpool_wire::ir::ReasoningIntent::default()
        );
        for surface in REASONING_SURFACES {
            let body = encode_for_surface(&request, surface);
            assert_eq!(
                encoded_reasoning(&body, surface),
                None,
                "{surface:?} must carry no reasoning field without a preference: {body}"
            );
            let keys = reasoning_keys(&body);
            assert!(
                keys.is_empty(),
                "{surface:?} must carry no reasoning content at all without a \
                 preference, but the body carries {keys:?}: {body}"
            );
        }
    }
}

/// Direct stateless OpenAI Responses surface.
///
/// These tests pin the *shared-kernel* grammar and stream projection for a
/// direct provider request. They deliberately exercise `encode_openai_responses`
/// and `openai_responses_stream` rather than the hosted/stateful Responses
/// program subsystem, which is a different contract and out of scope here.
#[cfg(test)]
mod responses_surface_tests {
    use super::*;
    use crate::{ChatEvent, ChatRequest, ContentPart, Message, ToolDefinition};
    use futures_util::StreamExt;

    fn responses_request() -> ChatRequest {
        ChatRequest {
            messages: vec![Message::User {
                content: vec![ContentPart::Text {
                    text: "hello".to_string().into(),
                }],
            }],
            model: "gpt-6-luna".to_string(),
            tools: None,
            system: Some("be brief".to_string()),
            temperature: None,
            top_p: None,
            max_tokens: Some(256),
            response_format: None,
            thinking_budget: None,
            reasoning_effort: None,
            context: crate::ProviderRequestContext::default(),
        }
    }

    #[test]
    fn responses_body_uses_input_grammar_not_chat_messages() {
        let body = encode_openai_responses(&responses_request(), true).unwrap();
        let input = body
            .get("input")
            .and_then(Value::as_array)
            .expect("Responses uses `input`, not `messages`");
        assert!(body.get("messages").is_none());
        let user = input
            .iter()
            .find(|item| item.get("role").and_then(Value::as_str) == Some("user"))
            .expect("user message present");
        let block = &user["content"][0];
        assert_eq!(block["type"], "input_text");
        assert_eq!(block["text"], "hello");
    }

    #[test]
    fn responses_body_is_stateless_and_never_uses_the_hosted_program_path() {
        let body = encode_openai_responses(&responses_request(), true).unwrap();
        // `store: false` is what makes this a direct stateless request rather
        // than a server-side stored program.
        assert_eq!(body["store"], Value::Bool(false));
        // Hosted-program-only fields must not leak into the direct surface.
        for hosted_only in ["previous_response_id", "conversation", "background"] {
            assert!(
                body.get(hosted_only).is_none(),
                "hosted-only field {hosted_only} must not be sent on the direct surface"
            );
        }
    }

    #[test]
    fn responses_keeps_its_own_token_field_spelling() {
        let body = encode_openai_responses(&responses_request(), false).unwrap();
        // The Chat-only `max_completion_tokens` -> `max_tokens` correction must
        // not be applied to the Responses surface.
        assert_eq!(body["max_output_tokens"], 256);
        assert!(body.get("max_tokens").is_none());
        assert!(body.get("max_completion_tokens").is_none());
    }

    #[test]
    fn responses_preserves_tools_in_responses_grammar() {
        let mut request = responses_request();
        request.tools = Some(vec![ToolDefinition {
            name: "read_file".to_string(),
            description: "read a file".to_string(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": { "path": { "type": "string" } },
            }),
            defer_loading: None,
        }]);
        let body = encode_openai_responses(&request, false).unwrap();
        let tools = body.get("tools").and_then(Value::as_array).expect("tools");
        assert_eq!(tools[0]["type"], "function");
        assert_eq!(tools[0]["name"], "read_file");
    }

    const RESPONSES_TEXT_STREAM: &str = concat!(
        "event: response.created\n",
        "data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_1\",\"model\":\"gpt-6-luna\"}}\n\n",
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Hello\"}\n\n",
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\" world\"}\n\n",
        "event: response.completed\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_1\",",
        "\"usage\":{\"input_tokens\":2,\"output_tokens\":3,\"total_tokens\":5}}}\n\n",
    );

    #[tokio::test]
    async fn responses_text_stream_projects_text_usage_and_finish() {
        let stream = futures_util::stream::iter([Ok::<_, std::io::Error>(
            RESPONSES_TEXT_STREAM.as_bytes().to_vec(),
        )]);
        let output: Vec<_> = openai_responses_stream(stream, None).collect().await;
        assert!(output.iter().all(Result::is_ok), "{output:?}");

        let text: String = output
            .iter()
            .filter_map(|event| match event {
                Ok(ChatEvent::TextDelta(text)) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "Hello world");

        let Some(Ok(ChatEvent::Finish { usage, .. })) = output.last() else {
            panic!("Responses stream must finish, got {:?}", output.last());
        };
        assert_eq!(usage.input_tokens, 2);
        assert_eq!(usage.output_tokens, 3);
        assert_eq!(usage.total_tokens, 5);
    }

    const RESPONSES_TOOL_STREAM: &str = concat!(
        "event: response.output_item.added\n",
        "data: {\"type\":\"response.output_item.added\",\"item\":{\"id\":\"fc_1\",",
        "\"type\":\"function_call\",\"call_id\":\"call_1\",\"name\":\"read_file\"}}\n\n",
        "event: response.function_call_arguments.delta\n",
        "data: {\"type\":\"response.function_call_arguments.delta\",\"item_id\":\"fc_1\",",
        "\"delta\":\"{\\\"path\\\":\"}\n\n",
        "event: response.output_item.done\n",
        "data: {\"type\":\"response.output_item.done\",\"item\":{\"id\":\"fc_1\",",
        "\"type\":\"function_call\",\"call_id\":\"call_1\",\"name\":\"read_file\",",
        "\"arguments\":\"{\\\"path\\\":\\\"a.txt\\\"}\"}}\n\n",
        "event: response.completed\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_1\",",
        "\"usage\":{\"input_tokens\":1,\"output_tokens\":1,\"total_tokens\":2}}}\n\n",
    );

    #[tokio::test]
    async fn responses_tool_stream_accumulates_a_completed_tool_call() {
        let stream = futures_util::stream::iter([Ok::<_, std::io::Error>(
            RESPONSES_TOOL_STREAM.as_bytes().to_vec(),
        )]);
        let output: Vec<_> = openai_responses_stream(stream, None).collect().await;
        assert!(output.iter().all(Result::is_ok), "{output:?}");

        let completed = output.iter().find_map(|event| match event {
            Ok(ChatEvent::ToolCall(call)) => {
                Some((call.name.to_string(), call.arguments.to_string()))
            }
            _ => None,
        });
        let (name, arguments) = completed.expect("a completed tool call must be accumulated");
        assert_eq!(name, "read_file");
        assert!(arguments.contains("a.txt"), "arguments were {arguments:?}");
    }

    #[tokio::test]
    async fn responses_stream_split_across_arbitrary_chunk_boundaries_is_stable() {
        // SSE framing must not depend on how the transport slices bytes.
        let bytes = RESPONSES_TEXT_STREAM.as_bytes();
        for split in 1..bytes.len() {
            let chunks = vec![
                Ok::<_, std::io::Error>(bytes[..split].to_vec()),
                Ok(bytes[split..].to_vec()),
            ];
            let output: Vec<_> = openai_responses_stream(futures_util::stream::iter(chunks), None)
                .collect()
                .await;
            assert!(
                output.iter().all(Result::is_ok),
                "split {split}: {output:?}"
            );
            let text: String = output
                .iter()
                .filter_map(|event| match event {
                    Ok(ChatEvent::TextDelta(text)) => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(text, "Hello world", "split {split}");
        }
    }

    #[tokio::test]
    async fn responses_stream_eof_before_completion_is_an_error() {
        // An upstream that stops before a terminal event must not be reported
        // as a successful completion.
        let truncated = "event: response.output_text.delta\n\
                          data: {\"type\":\"response.output_text.delta\",\"delta\":\"partial\"}\n\n";
        let stream =
            futures_util::stream::iter([Ok::<_, std::io::Error>(truncated.as_bytes().to_vec())]);
        let output: Vec<_> = openai_responses_stream(stream, None).collect().await;
        assert!(
            output.iter().any(Result::is_err),
            "unterminated Responses stream must fail, got {output:?}"
        );
    }

    #[tokio::test]
    async fn responses_provider_error_event_surfaces_an_error() {
        let failed = concat!(
            "event: error\n",
            "data: {\"type\":\"error\",\"error\":{\"message\":\"boom\",\"code\":\"server_error\"}}\n\n",
        );
        let stream =
            futures_util::stream::iter([Ok::<_, std::io::Error>(failed.as_bytes().to_vec())]);
        let output: Vec<_> = openai_responses_stream(stream, None).collect().await;
        assert!(
            output.iter().any(Result::is_err),
            "Responses error event must surface, got {output:?}"
        );
    }

    /// A request the shared kernel cannot represent must fail with the
    /// kernel's typed reason and structural field, not the historical
    /// opaque string alone. An empty tool name trips the kernel's
    /// `tools.name` validation on every surface.
    #[test]
    fn wire_encode_error_carries_kernel_reason_and_field() {
        use std::sync::Arc;
        let request = ChatRequest {
            messages: vec![Message::User {
                content: vec![ContentPart::Text {
                    text: Arc::new("hello".into()),
                }],
            }],
            model: "probe-model".into(),
            tools: Some(vec![ToolDefinition {
                name: String::new(),
                description: "nameless tool".into(),
                parameters: serde_json::json!({"type": "object"}),
                defer_loading: None,
            }]),
            system: None,
            temperature: None,
            top_p: None,
            max_tokens: None,
            response_format: None,
            thinking_budget: None,
            reasoning_effort: None,
            context: Default::default(),
        };
        let canonical = canonical_request(&request, None);
        let error = encode(&canonical, WireSurface::OpenaiChatCompletions, true)
            .expect_err("a nameless tool must fail shared wire encoding");
        let message = error.to_string();
        assert!(
            message.contains("wire_encode"),
            "error keeps the wire_encode code, got {message}"
        );
        assert!(
            message.contains("shared provider request encoding failed"),
            "error keeps the historical prefix, got {message}"
        );
        assert!(
            message.contains("tools.name"),
            "error carries the kernel's structural field, got {message}"
        );
    }
}
