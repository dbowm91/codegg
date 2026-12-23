//! ChatGPT Responses-only adapter for embedded Eggpass OAuth.
//!
//! The upstream `eggpass-provider` crate owns the proven request shaping:
//! Chat Completions → Responses translation, the forbidden-field policy
//! (`stream: true`, `store: false`, input array), and the incremental
//! Responses → Chat stream translation. This module is only the CodeGG
//! transport and provider surface around those protocol primitives.

use crate::auth_types::Credential;
use crate::error::ProviderError;
use crate::{create_http_client, ChatRequest, EventStream, ModelInfo, Provider};
use async_trait::async_trait;
use eggpass_provider::provider::openai::REQUEST_POLICY;
use eggpass_provider::translate::{chat_request_to_responses, ResponsesToChat};
use eggpass_provider::{apply_policy, normalize_catalogue, CatalogueKind};
use futures_util::{Stream, StreamExt};
use serde_json::Value;
use std::collections::HashMap;
use std::fmt::Display;
use std::sync::Arc;

#[derive(Clone)]
pub struct ChatGptProvider {
    pub id: String,
    pub name: String,
    credential: Credential,
    base_url: String,
    client: eggfetch_core::Client,
}

impl ChatGptProvider {
    pub fn new(id: &str, name: &str, credential: Credential, base_url: &str) -> Self {
        Self {
            id: id.to_string(),
            name: name.to_string(),
            credential,
            base_url: base_url.trim_end_matches('/').to_string(),
            client: create_http_client(),
        }
    }

    async fn active_secret(&self) -> Result<String, ProviderError> {
        let Some(oauth) = self.credential.oauth.as_ref() else {
            return Ok(self.credential.secret.clone());
        };
        oauth.access_token().await.map_err(|error| {
            ProviderError::Auth(format!(
                "OAuth credential for provider '{}' could not be refreshed: {error}",
                self.id
            ))
        })
    }

    async fn refresh_after_401(&self, failed_token: &str) -> Result<Option<String>, ProviderError> {
        let Some(oauth) = self.credential.oauth.as_ref() else {
            return Ok(None);
        };
        let refreshed = oauth.force_refresh(failed_token).await.map_err(|error| {
            ProviderError::Auth(format!(
                "OAuth token refresh failed for provider '{}': {error}",
                self.id
            ))
        })?;
        Ok(Some(refreshed))
    }

    /// Shape a Chat Completions body into a ChatGPT Responses body through
    /// the pinned eggpass-provider protocol helpers.
    fn shape_responses_body(chat_body: &[u8]) -> Result<Value, ProviderError> {
        let translated = chat_request_to_responses(chat_body)
            .map_err(|error| ProviderError::api(error.code(), error.message().to_string()))?;
        let shaped = apply_policy(&translated, &REQUEST_POLICY);
        serde_json::from_slice(&shaped).map_err(|_| {
            ProviderError::api("serialization", "shaped ChatGPT request was not valid JSON")
        })
    }

    /// Encode one CodeGG request for the Responses-only route.
    pub fn build_responses_body(&self, request: &ChatRequest) -> Result<Value, ProviderError> {
        let mut chat_body = crate::wire::encode_openai_chat(request, None, false)?;
        // Chat Completions carries the system prompt as a leading message.
        // Callers that still supply the provider-neutral `system` field get it
        // folded in here so the translator can lift it to `instructions`.
        if let Some(system) = request.system.as_deref().filter(|text| !text.is_empty()) {
            if let Some(messages) = chat_body.get_mut("messages").and_then(Value::as_array_mut) {
                let has_system = messages
                    .iter()
                    .any(|message| message.get("role").and_then(Value::as_str) == Some("system"));
                if !has_system {
                    messages.insert(0, serde_json::json!({"role": "system", "content": system}));
                }
            }
        }
        if request.tools.is_none() {
            if let Some(object) = chat_body.as_object_mut() {
                object.remove("tools");
                object.remove("tool_choice");
            }
        }
        if let Some(object) = chat_body.as_object_mut() {
            object.retain(|_, value| !value.is_null());
        }
        let bytes = serde_json::to_vec(&chat_body)
            .map_err(|error| ProviderError::api("serialization", error.to_string()))?;
        Self::shape_responses_body(&bytes)
    }

    async fn send_responses_request(
        &self,
        url: &str,
        body: &Value,
        token: &str,
    ) -> Result<eggfetch_core::Response, ProviderError> {
        let builder = self
            .client
            .post(url)
            .map_err(ProviderError::from)?
            .header("authorization", &format!("Bearer {token}"))
            .header("content-type", "application/json")
            .header("accept", "text/event-stream")
            .json(body)
            .map_err(|error| ProviderError::api("serialization", error.to_string()))?;
        builder.send().await.map_err(ProviderError::from)
    }

    async fn send_models_request(
        &self,
        url: &str,
        token: &str,
        response_byte_limit: usize,
    ) -> Result<eggfetch_core::Response, ProviderError> {
        let mut request = self
            .client
            .request(http::Method::GET, url)
            .map_err(ProviderError::from)?
            .timeout(crate::provider_core::non_streaming_timeout())
            .max_decoded_body_size(response_byte_limit)
            .header("accept", "application/json");
        if !token.is_empty() {
            request = request.header("authorization", &format!("Bearer {token}"));
        }
        request.send().await.map_err(ProviderError::from)
    }
}

fn translate_responses_stream<S, B, E>(
    stream: S,
    policy: Option<Arc<crate::ProviderWirePolicy>>,
) -> EventStream
where
    S: Stream<Item = Result<B, E>> + Send + Unpin + 'static,
    B: AsRef<[u8]> + Send + 'static,
    E: Display + Send + 'static,
{
    let translated = futures_util::stream::unfold(
        (stream, ResponsesToChat::new(), false),
        |(mut stream, mut translator, mut finished)| async move {
            if finished {
                return None;
            }
            loop {
                match stream.next().await {
                    Some(Ok(chunk)) => {
                        let out = translator.push(chunk.as_ref());
                        if out.is_empty() {
                            continue;
                        }
                        return Some((Ok(out), (stream, translator, finished)));
                    }
                    Some(Err(error)) => {
                        return Some((
                            Err(ProviderError::Stream(error.to_string())),
                            (stream, translator, true),
                        ));
                    }
                    None => {
                        finished = true;
                        let out = translator.finish();
                        if out.is_empty() {
                            return None;
                        }
                        return Some((Ok(out), (stream, translator, finished)));
                    }
                }
            }
        },
    );
    crate::wire::openai_chat_stream(Box::pin(translated), policy)
}

#[async_trait]
impl Provider for ChatGptProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn name(&self) -> &str {
        &self.name
    }

    async fn stream(&self, request: &ChatRequest) -> Result<EventStream, ProviderError> {
        let url = format!("{}/responses", self.base_url);
        let body = self.build_responses_body(request)?;
        let token = self.active_secret().await?;
        let mut response = self.send_responses_request(&url, &body, &token).await?;

        if response.status() == http::StatusCode::UNAUTHORIZED {
            if let Some(refreshed) = self.refresh_after_401(&token).await? {
                tracing::debug!("ChatGpt({}): retrying once after OAuth 401", self.name);
                response = self.send_responses_request(&url, &body, &refreshed).await?;
            }
        }

        if response.status() == http::StatusCode::TOO_MANY_REQUESTS {
            return Err(ProviderError::rate_limit_from_headers(response.headers()));
        }
        if !response.status().is_success() {
            let status = response.status();
            return Err(ProviderError::from_http_status(
                status.as_u16(),
                format!("ChatGPT request failed with HTTP {status}"),
            ));
        }

        let stream = response.bytes_stream().map_err(ProviderError::from)?;
        let policy = Some(
            request
                .context
                .wire_policy
                .clone()
                .unwrap_or_else(|| Arc::new(crate::ProviderWirePolicy::default())),
        );
        Ok(translate_responses_stream(stream, policy))
    }

    async fn models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        let options = crate::eggpool::EggpoolProbeOptions::default();
        let url = format!("{}/models", self.base_url);
        let token = self.active_secret().await?;
        let mut response = self
            .send_models_request(&url, &token, options.response_byte_limit)
            .await?;

        if response.status() == http::StatusCode::UNAUTHORIZED {
            if let Some(refreshed) = self.refresh_after_401(&token).await? {
                response = self
                    .send_models_request(&url, &refreshed, options.response_byte_limit)
                    .await?;
            }
        }
        if !response.status().is_success() {
            let status = response.status();
            return Err(ProviderError::from_http_status(
                status.as_u16(),
                if matches!(status.as_u16(), 401 | 403) {
                    "ChatGPT OAuth access token was rejected"
                } else {
                    "ChatGPT model catalog request failed"
                },
            ));
        }
        if response
            .content_length()
            .is_some_and(|length| length > options.response_byte_limit as u64)
        {
            return Err(ProviderError::api(
                "model_catalog",
                "ChatGPT model catalog exceeded the response size limit",
            ));
        }
        let body = response.bytes().await.map_err(ProviderError::from)?;
        let normalized = normalize_catalogue(CatalogueKind::SlugArray, &body);
        let (summaries, overlay) =
            crate::eggpool::parse_compatible_models_response_with_overlays(&normalized, &options)
                .map_err(|error| {
                ProviderError::api(
                    "model_catalog",
                    format!(
                        "ChatGPT model catalog could not be parsed ({})",
                        error.reason_code().as_str()
                    ),
                )
            })?;

        let normalized_value: Value = serde_json::from_slice(&normalized).unwrap_or(Value::Null);
        let mut metadata: HashMap<&str, &Value> = HashMap::new();
        for entry in normalized_value
            .get("data")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            if let Some(id) = entry.get("id").and_then(Value::as_str) {
                metadata.insert(id, entry);
            }
        }

        Ok(summaries
            .into_iter()
            .map(|summary| {
                let entry = metadata.get(summary.id.as_str()).copied();
                let context_window = entry
                    .and_then(|entry| {
                        entry
                            .get("context_length")
                            .or_else(|| entry.get("context_window"))
                            .and_then(Value::as_u64)
                            .or_else(|| {
                                entry
                                    .get("limit")
                                    .and_then(|limit| limit.get("context"))
                                    .and_then(Value::as_u64)
                            })
                    })
                    .unwrap_or(0) as usize;
                let max_output_tokens = entry
                    .and_then(|entry| entry.get("max_output_tokens"))
                    .and_then(Value::as_u64)
                    .map(|value| value as usize);
                let reasoning_capability = overlay
                    .for_model(&summary.id)
                    .map(|record| record.record().clone());
                ModelInfo {
                    id: summary.id,
                    name: summary.name,
                    provider: self.id.clone(),
                    context_window,
                    max_output_tokens,
                    supports_tools: false,
                    supports_vision: false,
                    variants: Vec::new(),
                    reasoning_capability,
                }
            })
            .collect())
    }

    fn clone_box(&self) -> Box<dyn Provider> {
        Box::new(self.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth_types::Credential;
    use crate::{Message, ProviderRequestContext};
    use eggpass_provider::provider::openai::REJECTED_FIELDS;
    use futures_util::StreamExt;
    use serde_json::json;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::thread;

    struct CapturedRequest {
        request_line: String,
        headers: Vec<(String, String)>,
        body: String,
    }

    impl CapturedRequest {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.as_str())
        }
    }

    fn read_request(stream: &mut TcpStream) -> CapturedRequest {
        let mut bytes = Vec::new();
        let mut chunk = [0u8; 4096];
        let header_end = loop {
            let read = stream.read(&mut chunk).expect("read request");
            if read == 0 {
                break bytes.len();
            }
            bytes.extend_from_slice(&chunk[..read]);
            if let Some(position) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
                break position + 4;
            }
        };
        let head = String::from_utf8_lossy(&bytes[..header_end]).to_string();
        let mut lines = head.split("\r\n");
        let request_line = lines.next().unwrap_or_default().to_string();
        let mut headers = Vec::new();
        let mut content_length = 0usize;
        for line in lines {
            if let Some((name, value)) = line.split_once(':') {
                let value = value.trim();
                if name.eq_ignore_ascii_case("content-length") {
                    content_length = value.parse().unwrap_or(0);
                }
                headers.push((name.to_string(), value.to_string()));
            }
        }
        while bytes.len() < header_end + content_length {
            let read = stream.read(&mut chunk).expect("read body");
            if read == 0 {
                break;
            }
            bytes.extend_from_slice(&chunk[..read]);
        }
        let body = String::from_utf8_lossy(&bytes[header_end..]).to_string();
        CapturedRequest {
            request_line,
            headers,
            body,
        }
    }

    fn spawn_server(
        response: &'static str,
        content_type: &'static str,
    ) -> (String, thread::JoinHandle<CapturedRequest>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind stub");
        let addr = listener.local_addr().expect("stub address");
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let captured = read_request(&mut stream);
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                response.len()
            )
            .expect("write headers");
            stream.write_all(response.as_bytes()).expect("write body");
            stream.flush().ok();
            captured
        });
        (format!("http://{addr}/v1"), handle)
    }

    fn provider_at(base: &str) -> ChatGptProvider {
        ChatGptProvider::new(
            "chatgpt_oauth",
            "ChatGPT (OAuth)",
            Credential::bearer("oauth-access-token", None),
            base,
        )
    }

    fn chat_request() -> ChatRequest {
        ChatRequest {
            messages: vec![Message::User {
                content: vec![crate::ContentPart::Text {
                    text: "hello".to_string().into(),
                }],
            }],
            model: "gpt-5.4".to_string(),
            tools: None,
            system: Some("be concise".to_string()),
            temperature: Some(0.7),
            top_p: Some(0.9),
            max_tokens: Some(128),
            response_format: None,
            thinking_budget: None,
            reasoning_effort: None,
            context: ProviderRequestContext::default(),
        }
    }

    #[test]
    fn every_rejected_field_is_stripped_and_required_fields_enforced() {
        let mut body = serde_json::Map::new();
        body.insert("model".to_string(), json!("gpt-5.4"));
        body.insert(
            "messages".to_string(),
            json!([{"role": "user", "content": "hello"}]),
        );
        for (index, field) in REJECTED_FIELDS.iter().enumerate() {
            body.insert((*field).to_string(), json!(format!("forbidden-{index}")));
        }
        body.insert("max_output_tokens".to_string(), json!(64));
        let bytes = serde_json::to_vec(&Value::Object(body)).expect("json");

        let shaped = ChatGptProvider::shape_responses_body(&bytes).expect("shape");
        for field in REJECTED_FIELDS {
            assert!(
                shaped.get(*field).is_none(),
                "forbidden field '{field}' reached the Responses body"
            );
        }
        assert_eq!(shaped["stream"], json!(true));
        assert_eq!(shaped["store"], json!(false));
        assert!(shaped["input"].is_array(), "input must be an array");
        assert_eq!(shaped["max_output_tokens"], json!(64));
    }

    #[test]
    fn request_builder_encodes_responses_input_and_forces_streaming() {
        let provider = provider_at("https://api.openai.com/v1");
        let body = provider
            .build_responses_body(&chat_request())
            .expect("build body");
        assert_eq!(body["model"], json!("gpt-5.4"));
        assert_eq!(body["stream"], json!(true));
        assert_eq!(body["store"], json!(false));
        assert!(body["input"].is_array());
        assert!(body.get("messages").is_none());
        assert!(body.get("temperature").is_none());
        assert!(body.get("top_p").is_none());
        assert_eq!(body["max_output_tokens"], json!(128));
        assert_eq!(body["instructions"], json!("be concise"));
    }

    const RESPONSES_SSE: &str = concat!(
        "event: response.created\n",
        "data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_1\",\"model\":\"gpt-5.4\"}}\n\n",
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"hi\"}\n\n",
        "event: response.completed\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_1\",\"status\":\"completed\",\"usage\":{\"input_tokens\":3,\"output_tokens\":1,\"total_tokens\":4}}}\n\n",
    );

    #[tokio::test]
    async fn stream_posts_responses_with_bearer_and_translates_sse() {
        let (base, handle) = spawn_server(RESPONSES_SSE, "text/event-stream");
        let mut events = provider_at(&base)
            .stream(&chat_request())
            .await
            .expect("stream starts");
        let mut text = String::new();
        let mut finish = None;
        while let Some(event) = events.next().await {
            match event.expect("stream event") {
                crate::ChatEvent::TextDelta(delta) => text.push_str(&delta),
                crate::ChatEvent::Finish { stop_reason, usage } => {
                    finish = Some((stop_reason.to_string(), usage));
                }
                _ => {}
            }
        }
        let captured = handle.join().expect("server joins");
        assert!(
            captured.request_line.contains("POST /v1/responses "),
            "unexpected request line: {}",
            captured.request_line
        );
        assert_eq!(
            captured.header("authorization"),
            Some("Bearer oauth-access-token")
        );
        let body: Value = serde_json::from_str(&captured.body).expect("json body");
        assert_eq!(body["stream"], json!(true));
        assert_eq!(body["store"], json!(false));
        assert!(body["input"].is_array());
        for field in REJECTED_FIELDS {
            assert!(body.get(*field).is_none(), "field '{field}' was sent");
        }
        assert_eq!(text, "hi");
        let (_, usage) = finish.expect("finish event");
        assert_eq!(usage.input_tokens, 3);
        assert_eq!(usage.output_tokens, 1);
    }

    #[tokio::test]
    async fn models_normalizes_slug_catalogue_and_preserves_metadata() {
        let response = r#"{"models":[
            {"slug":"gpt-5.4","visibility":"list","display_name":"GPT 5.4","context_window":400000,"default_reasoning_level":"medium","supported_reasoning_levels":[{"effort":"low"},{"effort":"high"}]},
            {"slug":"hidden-model","visibility":"hide"}
        ]}"#;
        let (base, handle) = spawn_server(response, "application/json");
        let models = provider_at(&base).models().await.expect("models");
        let captured = handle.join().expect("server joins");
        assert!(captured.request_line.contains("GET /v1/models "));
        assert_eq!(
            captured.header("authorization"),
            Some("Bearer oauth-access-token")
        );
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "gpt-5.4");
        assert_eq!(models[0].name, "GPT 5.4");
        assert_eq!(models[0].provider, "chatgpt_oauth");
        assert_eq!(models[0].context_window, 400000);
        assert!(models[0].reasoning_capability.is_some());
    }
}
