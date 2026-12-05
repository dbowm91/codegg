use crate::media_capability::{MediaKind, MediaSupport};
use crate::{ChatRequest, ContentPart, Message, ProviderError};

pub const P002_MAX_ATTACHMENT_BYTES: usize = 16_777_216;
pub const P002_MAX_ATTACHMENTS_PER_TOOL_RESULT: usize = 4;
pub const P002_MAX_ATTACHMENTS_PER_TURN: usize = 4;
pub const GEMINI_INLINE_REQUEST_LIMIT_BYTES: usize = 20_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderMediaFamily {
    Anthropic,
    BedrockConverse,
    OpenAiChatCompletions,
    ResponsesApi,
    Gemini,
}

impl ProviderMediaFamily {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Anthropic => "Anthropic",
            Self::BedrockConverse => "Bedrock Converse",
            Self::OpenAiChatCompletions => "OpenAI chat completions",
            Self::ResponsesApi => "Responses API",
            Self::Gemini => "Gemini",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaEncoding {
    Unsupported,
    AnthropicBase64Image,
    AnthropicPdf,
    BedrockImageBlock,
    BedrockDocumentBlock,
    OpenAiImageUrl,
    OpenAiInputAudio,
    ResponsesInputImage,
    ResponsesInputFile,
    ResponsesInputAudio,
    GeminiInlineData,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaBound {
    pub family: ProviderMediaFamily,
    pub kind: MediaKind,
    pub encoding: MediaEncoding,
    pub max_bytes: Option<usize>,
    pub required_media_type: Option<&'static str>,
}

const P002_LIMIT: Option<usize> = Some(P002_MAX_ATTACHMENT_BYTES);
const UNSUPPORTED: Option<usize> = None;

pub const MEDIA_BOUNDS: &[MediaBound] = &[
    MediaBound {
        family: ProviderMediaFamily::Anthropic,
        kind: MediaKind::Image,
        encoding: MediaEncoding::AnthropicBase64Image,
        max_bytes: Some(10_000_000),
        required_media_type: None,
    },
    MediaBound {
        family: ProviderMediaFamily::Anthropic,
        kind: MediaKind::Document,
        encoding: MediaEncoding::AnthropicPdf,
        max_bytes: P002_LIMIT,
        required_media_type: Some("application/pdf"),
    },
    MediaBound {
        family: ProviderMediaFamily::Anthropic,
        kind: MediaKind::Audio,
        encoding: MediaEncoding::Unsupported,
        max_bytes: UNSUPPORTED,
        required_media_type: None,
    },
    MediaBound {
        family: ProviderMediaFamily::Anthropic,
        kind: MediaKind::Video,
        encoding: MediaEncoding::Unsupported,
        max_bytes: UNSUPPORTED,
        required_media_type: None,
    },
    MediaBound {
        family: ProviderMediaFamily::BedrockConverse,
        kind: MediaKind::Image,
        encoding: MediaEncoding::BedrockImageBlock,
        max_bytes: Some(5_000_000),
        required_media_type: None,
    },
    MediaBound {
        family: ProviderMediaFamily::BedrockConverse,
        kind: MediaKind::Document,
        encoding: MediaEncoding::BedrockDocumentBlock,
        max_bytes: P002_LIMIT,
        required_media_type: None,
    },
    MediaBound {
        family: ProviderMediaFamily::BedrockConverse,
        kind: MediaKind::Audio,
        encoding: MediaEncoding::Unsupported,
        max_bytes: UNSUPPORTED,
        required_media_type: None,
    },
    MediaBound {
        family: ProviderMediaFamily::BedrockConverse,
        kind: MediaKind::Video,
        encoding: MediaEncoding::Unsupported,
        max_bytes: UNSUPPORTED,
        required_media_type: None,
    },
    MediaBound {
        family: ProviderMediaFamily::OpenAiChatCompletions,
        kind: MediaKind::Image,
        encoding: MediaEncoding::OpenAiImageUrl,
        max_bytes: P002_LIMIT,
        required_media_type: None,
    },
    MediaBound {
        family: ProviderMediaFamily::OpenAiChatCompletions,
        kind: MediaKind::Document,
        encoding: MediaEncoding::Unsupported,
        max_bytes: UNSUPPORTED,
        required_media_type: None,
    },
    MediaBound {
        family: ProviderMediaFamily::OpenAiChatCompletions,
        kind: MediaKind::Audio,
        encoding: MediaEncoding::OpenAiInputAudio,
        max_bytes: P002_LIMIT,
        required_media_type: None,
    },
    MediaBound {
        family: ProviderMediaFamily::OpenAiChatCompletions,
        kind: MediaKind::Video,
        encoding: MediaEncoding::Unsupported,
        max_bytes: UNSUPPORTED,
        required_media_type: None,
    },
    MediaBound {
        family: ProviderMediaFamily::ResponsesApi,
        kind: MediaKind::Image,
        encoding: MediaEncoding::ResponsesInputImage,
        max_bytes: P002_LIMIT,
        required_media_type: None,
    },
    MediaBound {
        family: ProviderMediaFamily::ResponsesApi,
        kind: MediaKind::Document,
        encoding: MediaEncoding::ResponsesInputFile,
        max_bytes: P002_LIMIT,
        required_media_type: None,
    },
    MediaBound {
        family: ProviderMediaFamily::ResponsesApi,
        kind: MediaKind::Audio,
        encoding: MediaEncoding::ResponsesInputAudio,
        max_bytes: P002_LIMIT,
        required_media_type: None,
    },
    MediaBound {
        family: ProviderMediaFamily::ResponsesApi,
        kind: MediaKind::Video,
        encoding: MediaEncoding::Unsupported,
        max_bytes: UNSUPPORTED,
        required_media_type: None,
    },
    MediaBound {
        family: ProviderMediaFamily::Gemini,
        kind: MediaKind::Image,
        encoding: MediaEncoding::GeminiInlineData,
        max_bytes: P002_LIMIT,
        required_media_type: None,
    },
    MediaBound {
        family: ProviderMediaFamily::Gemini,
        kind: MediaKind::Document,
        encoding: MediaEncoding::GeminiInlineData,
        max_bytes: P002_LIMIT,
        required_media_type: None,
    },
    MediaBound {
        family: ProviderMediaFamily::Gemini,
        kind: MediaKind::Audio,
        encoding: MediaEncoding::GeminiInlineData,
        max_bytes: P002_LIMIT,
        required_media_type: None,
    },
    MediaBound {
        family: ProviderMediaFamily::Gemini,
        kind: MediaKind::Video,
        encoding: MediaEncoding::GeminiInlineData,
        max_bytes: P002_LIMIT,
        required_media_type: None,
    },
];

pub fn bound_for(family: ProviderMediaFamily, kind: MediaKind) -> &'static MediaBound {
    MEDIA_BOUNDS
        .iter()
        .find(|bound| bound.family == family && bound.kind == kind)
        .expect("every provider media family has one row per kind")
}

pub fn effective_media_limit(family: ProviderMediaFamily, kind: MediaKind) -> Option<usize> {
    bound_for(family, kind)
        .max_bytes
        .map(|family_limit| family_limit.min(P002_MAX_ATTACHMENT_BYTES))
}

pub fn validate_request_media(
    request: &ChatRequest,
    family: ProviderMediaFamily,
) -> Result<(), ProviderError> {
    let capabilities = request
        .context
        .wire_policy
        .as_deref()
        .map(|policy| policy.media);
    for message in &request.messages {
        let content = match message {
            Message::User { content } | Message::Assistant { content, .. } => content.as_slice(),
            Message::System { .. } | Message::Tool { .. } => continue,
        };
        for part in content {
            let Some((kind, media_type, payload)) = media_part(part) else {
                continue;
            };
            if !capabilities
                .map(|media| media.support(kind) == MediaSupport::Supported)
                .unwrap_or(false)
            {
                return Err(capability_error(kind, request, family));
            }
            let bound = bound_for(family, kind);
            let Some(limit) = effective_media_limit(family, kind) else {
                return Err(capability_error(kind, request, family));
            };
            if bound
                .required_media_type
                .is_some_and(|required| media_type != Some(required))
            {
                return Err(capability_error(kind, request, family));
            }
            if let Some(payload) = payload {
                let measured = decoded_base64_len(payload);
                if measured > limit {
                    return Err(ProviderError::api(
                        "media_too_large",
                        format!(
                            "media_too_large kind={} model={} family={} measured_bytes={} limit_bytes={}",
                            kind.as_str(), request.model, family.as_str(), measured, limit
                        ),
                    ));
                }
            }
        }
    }
    if family == ProviderMediaFamily::Gemini {
        let measured = gemini_request_payload_size(request);
        if measured > GEMINI_INLINE_REQUEST_LIMIT_BYTES {
            return Err(ProviderError::api(
                "media_too_large",
                format!(
                    "media_too_large kind=request model={} family={} measured_bytes={} limit_bytes={}",
                    request.model,
                    family.as_str(),
                    measured,
                    GEMINI_INLINE_REQUEST_LIMIT_BYTES
                ),
            ));
        }
    }
    Ok(())
}

fn capability_error(
    kind: MediaKind,
    request: &ChatRequest,
    family: ProviderMediaFamily,
) -> ProviderError {
    ProviderError::api(
        "media_capability_mismatch",
        format!(
            "media_capability_mismatch kind={} model={} family={}",
            kind.as_str(),
            request.model,
            family.as_str()
        ),
    )
}

fn media_part(part: &ContentPart) -> Option<(MediaKind, Option<&str>, Option<&str>)> {
    match part {
        ContentPart::Image { image_url } => {
            let uri = image_url.url.as_str();
            let data = uri
                .strip_prefix("data:")
                .and_then(|rest| rest.split_once(';'))
                .and_then(|(media_type, rest)| {
                    rest.strip_prefix("base64,")
                        .map(|payload| (media_type, payload))
                });
            Some((
                MediaKind::Image,
                data.map(|(kind, _)| kind),
                data.map(|(_, payload)| payload),
            ))
        }
        ContentPart::Audio { data, media_type } => Some((
            MediaKind::Audio,
            Some(media_type.as_str()),
            Some(data.as_str()),
        )),
        ContentPart::Document {
            data, media_type, ..
        } => {
            let kind = if media_type.starts_with("video/") {
                MediaKind::Video
            } else {
                MediaKind::Document
            };
            Some((kind, Some(media_type.as_str()), Some(data.as_str())))
        }
        ContentPart::Text { .. } | ContentPart::Reasoning { .. } => None,
    }
}

fn decoded_base64_len(payload: &str) -> usize {
    let bytes = payload.len();
    let padding = payload
        .as_bytes()
        .iter()
        .rev()
        .take_while(|byte| **byte == b'=')
        .count()
        .min(2);
    bytes
        .saturating_div(4)
        .saturating_mul(3)
        .saturating_sub(padding)
}

fn gemini_request_payload_size(request: &ChatRequest) -> usize {
    let has_system_message = request
        .messages
        .iter()
        .any(|message| matches!(message, Message::System { .. }));
    let mut size = if has_system_message {
        0
    } else {
        request.system.as_deref().map_or(0, str::len)
    };
    for message in &request.messages {
        match message {
            Message::System { content } | Message::Tool { content, .. } => {
                size = size.saturating_add(content.len());
            }
            Message::User { content } | Message::Assistant { content, .. } => {
                for part in content {
                    size = size.saturating_add(match part {
                        ContentPart::Text { text } => text.len(),
                        ContentPart::Image { image_url } => image_data_len(&image_url.url),
                        ContentPart::Audio { data, .. } | ContentPart::Document { data, .. } => {
                            data.len()
                        }
                        ContentPart::Reasoning { .. } => 0,
                    });
                }
            }
        }
    }
    size
}

fn image_data_len(uri: &str) -> usize {
    uri.strip_prefix("data:")
        .and_then(|rest| rest.split_once(';'))
        .and_then(|(_, rest)| rest.strip_prefix("base64,"))
        .map_or(0, str::len)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media_capability::MediaCapabilities;

    #[test]
    fn family_table_covers_each_media_kind_and_caps_effective_sizes() {
        assert_eq!(MEDIA_BOUNDS.len(), 20);
        for family in [
            ProviderMediaFamily::Anthropic,
            ProviderMediaFamily::BedrockConverse,
            ProviderMediaFamily::OpenAiChatCompletions,
            ProviderMediaFamily::ResponsesApi,
            ProviderMediaFamily::Gemini,
        ] {
            for kind in [
                MediaKind::Image,
                MediaKind::Document,
                MediaKind::Audio,
                MediaKind::Video,
            ] {
                let bound = bound_for(family, kind);
                assert_eq!(
                    bound.max_bytes.is_some(),
                    bound.encoding != MediaEncoding::Unsupported
                );
                assert!(bound.max_bytes.unwrap_or(0) <= P002_MAX_ATTACHMENT_BYTES);
                assert_eq!(effective_media_limit(family, kind), bound.max_bytes);
            }
        }
        assert_eq!(
            effective_media_limit(ProviderMediaFamily::Anthropic, MediaKind::Image),
            Some(10_000_000)
        );
        assert_eq!(
            effective_media_limit(ProviderMediaFamily::BedrockConverse, MediaKind::Image),
            Some(5_000_000)
        );
        assert_eq!(
            effective_media_limit(ProviderMediaFamily::Gemini, MediaKind::Image),
            Some(P002_MAX_ATTACHMENT_BYTES)
        );
    }

    fn image_request(data: String, family_caps: MediaCapabilities) -> ChatRequest {
        let mut request = ChatRequest {
            messages: vec![Message::User {
                content: vec![ContentPart::Image {
                    image_url: crate::ImageUrl {
                        url: format!("data:image/png;base64,{data}").into(),
                    },
                }],
            }],
            model: "fixture-model".into(),
            tools: None,
            system: None,
            temperature: None,
            top_p: None,
            max_tokens: None,
            response_format: None,
            thinking_budget: None,
            reasoning_effort: None,
            context: Default::default(),
        };
        request.context.wire_policy = Some(std::sync::Arc::new(crate::ProviderWirePolicy {
            media: family_caps,
            ..Default::default()
        }));
        request
    }

    fn media_request(kind: MediaKind) -> ChatRequest {
        let part = match kind {
            MediaKind::Image => ContentPart::Image {
                image_url: crate::ImageUrl {
                    url: "data:image/png;base64,AQID".to_string().into(),
                },
            },
            MediaKind::Audio => ContentPart::Audio {
                data: "AQID".to_string().into(),
                media_type: "audio/wav".to_string().into(),
            },
            MediaKind::Document => ContentPart::Document {
                data: "AQID".to_string().into(),
                media_type: "application/pdf".to_string().into(),
                name: None,
            },
            MediaKind::Video => ContentPart::Document {
                data: "AQID".to_string().into(),
                media_type: "video/mp4".to_string().into(),
                name: None,
            },
        };
        let mut capabilities = MediaCapabilities::default();
        match kind {
            MediaKind::Image => capabilities.image = MediaSupport::Supported,
            MediaKind::Audio => capabilities.audio = MediaSupport::Supported,
            MediaKind::Document => capabilities.document = MediaSupport::Supported,
            MediaKind::Video => capabilities.video = MediaSupport::Supported,
        }
        let mut request = ChatRequest {
            messages: vec![Message::User {
                content: vec![part],
            }],
            model: "fixture-model".into(),
            tools: None,
            system: None,
            temperature: None,
            top_p: None,
            max_tokens: None,
            response_format: None,
            thinking_budget: None,
            reasoning_effort: None,
            context: Default::default(),
        };
        request.context.wire_policy = Some(std::sync::Arc::new(crate::ProviderWirePolicy {
            media: capabilities,
            ..Default::default()
        }));
        request
    }

    fn encoded_media_body(
        family: ProviderMediaFamily,
        request: &ChatRequest,
    ) -> Result<serde_json::Value, ProviderError> {
        match family {
            ProviderMediaFamily::Anthropic => crate::wire::encode_anthropic_messages(request),
            ProviderMediaFamily::BedrockConverse => crate::bedrock::BedrockProvider::new(
                "us-east-1".into(),
                "fixture-key".into(),
                "fixture-secret".into(),
            )
            .build_body(request),
            ProviderMediaFamily::OpenAiChatCompletions => {
                crate::wire::encode_openai_chat(request, None, false)
            }
            ProviderMediaFamily::ResponsesApi => {
                crate::wire::encode_openai_responses(request, false)
            }
            ProviderMediaFamily::Gemini => crate::wire::encode_gemini(request),
        }
    }

    #[test]
    fn canonical_audio_mapping_preserves_payload_and_media_type() {
        let request = media_request(MediaKind::Audio);
        let canonical = crate::wire::canonical_request(&request, None);
        let block = &canonical.messages[0].content[0];
        assert_eq!(block.kind, eggpool_wire::ir::CanonicalBlockKind::Audio);
        let source = block.media.as_ref().expect("audio source");
        assert_eq!(source.media_type.as_deref(), Some("audio/wav"));
        assert_eq!(source.data.as_deref(), Some("AQID"));
    }

    #[test]
    fn canonical_document_mapping_preserves_mime_and_video_type() {
        let request = media_request(MediaKind::Document);
        let canonical = crate::wire::canonical_request(&request, None);
        let block = &canonical.messages[0].content[0];
        assert_eq!(block.kind, eggpool_wire::ir::CanonicalBlockKind::Document);
        let source = block.media.as_ref().expect("document source");
        assert_eq!(source.media_type.as_deref(), Some("application/pdf"));
        assert_eq!(source.data.as_deref(), Some("AQID"));
        let video_request = media_request(MediaKind::Video);
        let video = crate::wire::canonical_request(&video_request, None);
        assert_eq!(
            video.messages[0].content[0].kind,
            eggpool_wire::ir::CanonicalBlockKind::Document
        );
        assert_eq!(
            video.messages[0].content[0]
                .media
                .as_ref()
                .unwrap()
                .media_type
                .as_deref(),
            Some("video/mp4")
        );
        let Message::User { content } = &video_request.messages[0] else {
            unreachable!()
        };
        assert_eq!(media_part(&content[0]).unwrap().0, MediaKind::Video);
    }

    #[test]
    fn provider_media_bodies_match_stored_golden_fixtures() {
        let cases = [
            (
                "anthropic_image",
                ProviderMediaFamily::Anthropic,
                MediaKind::Image,
                include_str!("../tests/fixtures/media/anthropic_image.json"),
            ),
            (
                "anthropic_document",
                ProviderMediaFamily::Anthropic,
                MediaKind::Document,
                include_str!("../tests/fixtures/media/anthropic_document.json"),
            ),
            (
                "bedrock_image",
                ProviderMediaFamily::BedrockConverse,
                MediaKind::Image,
                include_str!("../tests/fixtures/media/bedrock_image.json"),
            ),
            (
                "bedrock_document",
                ProviderMediaFamily::BedrockConverse,
                MediaKind::Document,
                include_str!("../tests/fixtures/media/bedrock_document.json"),
            ),
            (
                "openai_chat_image",
                ProviderMediaFamily::OpenAiChatCompletions,
                MediaKind::Image,
                include_str!("../tests/fixtures/media/openai_chat_image.json"),
            ),
            (
                "openai_chat_audio",
                ProviderMediaFamily::OpenAiChatCompletions,
                MediaKind::Audio,
                include_str!("../tests/fixtures/media/openai_chat_audio.json"),
            ),
            (
                "responses_image",
                ProviderMediaFamily::ResponsesApi,
                MediaKind::Image,
                include_str!("../tests/fixtures/media/responses_image.json"),
            ),
            (
                "responses_document",
                ProviderMediaFamily::ResponsesApi,
                MediaKind::Document,
                include_str!("../tests/fixtures/media/responses_document.json"),
            ),
            (
                "responses_audio",
                ProviderMediaFamily::ResponsesApi,
                MediaKind::Audio,
                include_str!("../tests/fixtures/media/responses_audio.json"),
            ),
            (
                "gemini_image",
                ProviderMediaFamily::Gemini,
                MediaKind::Image,
                include_str!("../tests/fixtures/media/gemini_image.json"),
            ),
            (
                "gemini_document",
                ProviderMediaFamily::Gemini,
                MediaKind::Document,
                include_str!("../tests/fixtures/media/gemini_document.json"),
            ),
            (
                "gemini_audio",
                ProviderMediaFamily::Gemini,
                MediaKind::Audio,
                include_str!("../tests/fixtures/media/gemini_audio.json"),
            ),
            (
                "gemini_video",
                ProviderMediaFamily::Gemini,
                MediaKind::Video,
                include_str!("../tests/fixtures/media/gemini_video.json"),
            ),
        ];
        for (name, family, kind, fixture) in cases {
            let mut request = media_request(kind);
            if family == ProviderMediaFamily::OpenAiChatCompletions && kind == MediaKind::Audio {
                request.model = "gpt-4o-audio-preview".into();
            }
            let body = encoded_media_body(family, &request)
                .unwrap_or_else(|error| panic!("{name} failed to encode: {error}"));
            let actual = serde_json::to_string(&body).expect("body serializes");
            assert_eq!(
                actual.as_bytes(),
                fixture.trim_end_matches('\n').as_bytes(),
                "{name} body differs from its stored fixture"
            );
        }
    }

    /// The five image-accepting families serialize exactly the bytes the
    /// pre-media baseline produced for the same single-image request.
    ///
    /// These digests are not current output. They were recovered by
    /// extracting commit `1c40b84cb` with `git archive`, running *its own*
    /// encoders on the same request, and hashing the serialized bodies. Each
    /// digest pins two things: the encoder's bytes and the stored fixture, so
    /// regenerating a fixture from a regressed encoder cannot silently
    /// redefine the baseline.
    #[test]
    fn image_bodies_are_the_pre_media_baseline_bytes() {
        use sha2::{Digest, Sha256};

        let cases = [
            (
                "anthropic_image",
                ProviderMediaFamily::Anthropic,
                "5c9e5e7f8968e15a50d9c7d6da60a8c3c058b888c93de5eec9da32ffab7d1ac8",
                include_str!("../tests/fixtures/media/anthropic_image.json"),
            ),
            (
                "bedrock_image",
                ProviderMediaFamily::BedrockConverse,
                "eef85fc63c15c690f29a9616607effba40111b2eefae4be13f585f43d9ed39f9",
                include_str!("../tests/fixtures/media/bedrock_image.json"),
            ),
            (
                "openai_chat_image",
                ProviderMediaFamily::OpenAiChatCompletions,
                "ab2e324d9178d84162ff2cbfe0735022aa5ab3c224e0aba6c9c597ba3392d763",
                include_str!("../tests/fixtures/media/openai_chat_image.json"),
            ),
            (
                "responses_image",
                ProviderMediaFamily::ResponsesApi,
                "9b1ec6013eb2c8907aa07fc098917102b6a1e2fe47c29dc8805a559d486503f7",
                include_str!("../tests/fixtures/media/responses_image.json"),
            ),
            (
                "gemini_image",
                ProviderMediaFamily::Gemini,
                "58be0f7d10742ba9aa7b92f21ceedafb4f3ba9195028458ba9198283c5f2ca54",
                include_str!("../tests/fixtures/media/gemini_image.json"),
            ),
        ];
        for (name, family, baseline_digest, fixture) in cases {
            let body = encoded_media_body(family, &media_request(MediaKind::Image))
                .unwrap_or_else(|error| panic!("{name} failed to encode: {error}"));
            let serialized = serde_json::to_string(&body).expect("body serializes");
            assert_eq!(
                hex::encode(Sha256::digest(serialized.as_bytes())),
                baseline_digest,
                "{name} no longer serializes to the 1c40b84cb baseline body"
            );
            assert_eq!(
                hex::encode(Sha256::digest(fixture.trim_end_matches('\n').as_bytes())),
                baseline_digest,
                "{name} stored fixture is no longer the baseline body"
            );
        }
    }

    #[test]
    fn unsupported_family_kinds_refuse_instead_of_disappearing() {
        for family in [
            ProviderMediaFamily::Anthropic,
            ProviderMediaFamily::BedrockConverse,
            ProviderMediaFamily::OpenAiChatCompletions,
            ProviderMediaFamily::ResponsesApi,
            ProviderMediaFamily::Gemini,
        ] {
            for kind in [
                MediaKind::Image,
                MediaKind::Document,
                MediaKind::Audio,
                MediaKind::Video,
            ] {
                if bound_for(family, kind).encoding != MediaEncoding::Unsupported {
                    continue;
                }
                let error = encoded_media_body(family, &media_request(kind))
                    .expect_err("unsupported media must not be silently omitted");
                assert!(matches!(
                    error,
                    ProviderError::Api { code, .. } if code == "media_capability_mismatch"
                ));
            }
        }
    }

    #[test]
    fn bedrock_refuses_six_megabyte_image_while_anthropic_accepts_it() {
        let six_megabyte_base64 = "A".repeat(8_000_000);
        let caps = MediaCapabilities {
            image: MediaSupport::Supported,
            ..Default::default()
        };
        let request = image_request(six_megabyte_base64, caps);
        let error = validate_request_media(&request, ProviderMediaFamily::BedrockConverse)
            .expect_err("Bedrock image exceeds its 5 MB family bound");
        match error {
            ProviderError::Api { code, message, .. } => {
                assert_eq!(code, "media_too_large");
                assert!(message.contains("measured_bytes=6000000"));
                assert!(message.contains("limit_bytes=5000000"));
            }
            other => panic!("expected typed API error, got {other:?}"),
        }
        assert!(validate_request_media(&request, ProviderMediaFamily::Anthropic).is_ok());
    }

    #[test]
    fn unknown_capability_refusal_names_kind_model_and_family() {
        let request = image_request("AAAA".into(), MediaCapabilities::default());
        let error = validate_request_media(&request, ProviderMediaFamily::Gemini)
            .expect_err("unknown is withheld");
        match error {
            ProviderError::Api { code, message, .. } => {
                assert_eq!(code, "media_capability_mismatch");
                assert!(message.contains("kind=image"));
                assert!(message.contains("model=fixture-model"));
                assert!(message.contains("family=Gemini"));
            }
            other => panic!("expected typed API error, got {other:?}"),
        }
    }

    #[test]
    fn gemini_checks_combined_inline_payload_before_encoding() {
        let large = "A".repeat(11_000_000);
        let caps = MediaCapabilities {
            image: MediaSupport::Supported,
            ..Default::default()
        };
        let mut request = image_request(large.clone(), caps);
        if let Message::User { content } = &mut request.messages[0] {
            content.push(ContentPart::Image {
                image_url: crate::ImageUrl {
                    url: format!("data:image/png;base64,{large}").into(),
                },
            });
        }
        let error = validate_request_media(&request, ProviderMediaFamily::Gemini)
            .expect_err("two 11 MB inline payloads exceed Gemini's request budget");
        match error {
            ProviderError::Api { code, message, .. } => {
                assert_eq!(code, "media_too_large");
                assert!(message.contains("measured_bytes=22000000"));
                assert!(message.contains("limit_bytes=20000000"));
            }
            other => panic!("expected typed API error, got {other:?}"),
        }
    }
}
