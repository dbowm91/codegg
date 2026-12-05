use crate::provider::{ContentPart, ImageUrl, MediaCapabilities, MediaKind, MediaSupport};
use crate::tool::backend::ToolAttachment;
use image::{DynamicImage, ImageFormat};
use std::io::Cursor;
use std::sync::Arc;

pub const MAX_ATTACHMENTS_PER_RESULT: usize = 4;
pub const MAX_ATTACHMENTS_PER_TURN: usize = 4;
pub const MAX_MEDIA_BYTES_PER_ATTACHMENT: usize = 16_777_216;
pub const MAX_MEDIA_BYTES_PER_TURN: usize = 33_554_432;
pub const MAX_IMAGE_LONG_EDGE: u32 = 1_568;

#[derive(Debug, Default)]
pub(crate) struct MediaBudget {
    attachments: usize,
    bytes: usize,
    pub transcript_media: Vec<(String, crate::protocol::core::MediaPartDto)>,
}

#[derive(Debug)]
pub(crate) struct PreparedAttachment {
    pub attachment: ToolAttachment,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub original_width: Option<u32>,
    pub original_height: Option<u32>,
    pub resized: bool,
}

pub(crate) fn prepare_attachment(
    attachment: ToolAttachment,
    result_index: usize,
    budget: &mut MediaBudget,
) -> Result<PreparedAttachment, String> {
    if result_index >= MAX_ATTACHMENTS_PER_RESULT {
        return Err(format!(
            "attachment exceeds the per-result limit of {MAX_ATTACHMENTS_PER_RESULT}"
        ));
    }
    if attachment.bytes.len() > MAX_MEDIA_BYTES_PER_ATTACHMENT {
        return Err(format!(
            "{} exceeds the per-attachment byte limit",
            attachment.kind.as_str()
        ));
    }
    if !media_type_matches(attachment.kind, &attachment.media_type) {
        return Err(format!(
            "media type {} does not match kind {}",
            attachment.media_type,
            attachment.kind.as_str()
        ));
    }

    let mut attachment = attachment;
    let mut width = None;
    let mut height = None;
    let mut resized = false;
    let mut original_width = None;
    let mut original_height = None;
    if attachment.kind == MediaKind::Image {
        let decoded = image::load_from_memory(&attachment.bytes)
            .map_err(|_| "image could not be decoded for bounded processing".to_owned())?;
        let (image_width, image_height) = (decoded.width(), decoded.height());
        original_width = Some(image_width);
        original_height = Some(image_height);
        if image_width.max(image_height) > MAX_IMAGE_LONG_EDGE {
            let scale = MAX_IMAGE_LONG_EDGE as f64 / image_width.max(image_height) as f64;
            let next_width = ((image_width as f64 * scale).round() as u32).max(1);
            let next_height = ((image_height as f64 * scale).round() as u32).max(1);
            let reduced = decoded.resize_exact(
                next_width,
                next_height,
                image::imageops::FilterType::Lanczos3,
            );
            let format = if attachment.media_type == "image/jpeg" {
                ImageFormat::Jpeg
            } else {
                ImageFormat::Png
            };
            let mut output = Cursor::new(Vec::new());
            DynamicImage::ImageRgba8(reduced.to_rgba8())
                .write_to(&mut output, format)
                .map_err(|_| "image downscale failed".to_owned())?;
            attachment.bytes = output.into_inner();
            attachment.media_type = if format == ImageFormat::Jpeg {
                "image/jpeg"
            } else {
                "image/png"
            }
            .to_owned();
            width = Some(next_width);
            height = Some(next_height);
            resized = true;
        } else {
            width = Some(image_width);
            height = Some(image_height);
        }
    }
    if attachment.bytes.len() > MAX_MEDIA_BYTES_PER_ATTACHMENT {
        return Err(format!(
            "{} exceeds the per-attachment byte limit after processing",
            attachment.kind.as_str()
        ));
    }
    if budget.attachments >= MAX_ATTACHMENTS_PER_TURN {
        return Err(format!(
            "attachment exceeds the per-turn limit of {MAX_ATTACHMENTS_PER_TURN}"
        ));
    }
    if budget.bytes.saturating_add(attachment.bytes.len()) > MAX_MEDIA_BYTES_PER_TURN {
        return Err(format!(
            "attachment exceeds the per-turn byte limit of {MAX_MEDIA_BYTES_PER_TURN}"
        ));
    }
    budget.attachments += 1;
    budget.bytes += attachment.bytes.len();
    Ok(PreparedAttachment {
        attachment,
        width,
        height,
        original_width,
        original_height,
        resized,
    })
}

fn media_type_matches(kind: MediaKind, media_type: &str) -> bool {
    let mut parts = media_type.split('/');
    let (Some(major), Some(minor)) = (parts.next(), parts.next()) else {
        return false;
    };
    if parts.next().is_some()
        || major.is_empty()
        || minor.is_empty()
        || !media_type
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/.-+".contains(&byte))
    {
        return false;
    }
    match kind {
        MediaKind::Image => major == "image",
        MediaKind::Audio => major == "audio",
        MediaKind::Video => major == "video",
        MediaKind::Document => !matches!(major, "image" | "audio" | "video"),
    }
}

pub(crate) struct AttachmentOrigin<'a> {
    pub session_id: &'a str,
    pub turn_index: usize,
    pub tool_call_id: &'a str,
    pub tool_name: &'a str,
}

pub(crate) async fn prepare_tool_attachments(
    attachments: Vec<ToolAttachment>,
    capabilities: MediaCapabilities,
    budget: &mut MediaBudget,
    store: &dyn crate::context::ContextArtifactStore,
    storage_enabled: bool,
    origin: AttachmentOrigin<'_>,
) -> (Vec<ContentPart>, Vec<String>) {
    let mut parts = Vec::new();
    let mut withheld = Vec::new();
    for (index, attachment) in attachments.into_iter().enumerate() {
        let kind = attachment.kind;
        let label = attachment
            .name
            .as_deref()
            .map(|name| {
                name.chars()
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .collect::<String>()
            })
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| format!("{} attachment {}", kind.as_str(), index + 1));
        let prepared = match prepare_attachment(attachment, index, budget) {
            Ok(prepared) => prepared,
            Err(reason) => {
                withheld.push(format!(
                    "{} '{}' withheld: {}",
                    kind.as_str(),
                    label,
                    reason
                ));
                continue;
            }
        };
        if !storage_enabled {
            withheld.push(format!(
                "{} '{}' withheld: artifact storage is disabled",
                kind.as_str(),
                label
            ));
            continue;
        }
        let media_handle_id = format!("{}_media_{index}", origin.tool_call_id);
        let handle = match crate::context::ContextHandle::build_tool(
            origin.session_id,
            origin.turn_index,
            &media_handle_id,
        ) {
            Ok(handle) => handle,
            Err(error) => {
                withheld.push(format!(
                    "{} '{}' withheld: handle construction failed ({error})",
                    kind.as_str(),
                    label
                ));
                continue;
            }
        };
        let PreparedAttachment {
            attachment,
            width,
            height,
            original_width,
            original_height,
            resized,
        } = prepared;
        let size_bytes = attachment.bytes.len();
        let dimension = match (width, height) {
            (Some(width), Some(height)) if resized => format!(
                " {}x{} downscaled to {}x{}",
                original_width.unwrap_or(width),
                original_height.unwrap_or(height),
                width,
                height
            ),
            (Some(width), Some(height)) => format!(" {width}x{height}"),
            _ => String::new(),
        };
        let projected_media = match crate::context::projection::project_media_part(
            &crate::protocol::core::MediaPartDto {
                media_type: attachment.media_type.clone(),
                handle: handle.clone(),
                size_bytes: size_bytes as u64,
                name: attachment
                    .name
                    .clone()
                    .filter(|name| name.len() <= 256 && !name.chars().any(char::is_control)),
                width,
                height,
            },
        ) {
            Ok(media) => media,
            Err(reason) => {
                withheld.push(format!(
                    "{} '{}' withheld: media metadata refused ({reason})",
                    kind.as_str(),
                    label
                ));
                continue;
            }
        };
        let caption = format!(
            "[{} {}{} {} bytes {}]",
            kind.as_str(),
            attachment.media_type,
            dimension,
            size_bytes,
            handle
        );
        if let Err(error) = store.put_media_bytes(&handle, &attachment.bytes).await {
            withheld.push(format!(
                "{} '{}' withheld: artifact write failed ({})",
                kind.as_str(),
                label,
                error
            ));
            continue;
        }
        let artifact_kind = match kind {
            MediaKind::Image => crate::context::ArtifactKind::Image,
            MediaKind::Audio => crate::context::ArtifactKind::Audio,
            MediaKind::Video => crate::context::ArtifactKind::Video,
            MediaKind::Document => crate::context::ArtifactKind::Document,
        };
        let metadata = crate::context::ContextArtifact {
            handle: handle.clone(),
            session_id: origin.session_id.to_owned(),
            turn_index: origin.turn_index,
            tool_call_id: Some(origin.tool_call_id.to_owned()),
            tool_name: Some(origin.tool_name.to_owned()),
            kind: artifact_kind,
            created_at_ms: chrono::Utc::now().timestamp_millis(),
            content_hash: crate::context::stable_hash_hex(&attachment.bytes),
            redacted_content: caption.clone(),
            raw_bytes_len: size_bytes,
            estimated_tokens: crate::context::estimate_tokens(&caption),
        };
        if let Err(error) = store.put(metadata).await {
            withheld.push(format!(
                "{} '{}' withheld: artifact metadata write failed ({})",
                kind.as_str(),
                label,
                error
            ));
            continue;
        }
        let support = capabilities.support(kind);
        if support != MediaSupport::Supported {
            withheld.push(format!(
                "{} '{}' withheld at {}: capability is {:?}",
                kind.as_str(),
                label,
                handle,
                support
            ));
            continue;
        }
        let encoded = base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            &attachment.bytes,
        );
        let media_part = match kind {
            MediaKind::Image => ContentPart::Image {
                image_url: ImageUrl {
                    url: Arc::new(format!("data:{};base64,{}", attachment.media_type, encoded)),
                },
            },
            MediaKind::Audio => ContentPart::Audio {
                data: Arc::new(encoded),
                media_type: Arc::new(attachment.media_type),
            },
            MediaKind::Video | MediaKind::Document => ContentPart::Document {
                data: Arc::new(encoded),
                media_type: Arc::new(attachment.media_type),
                name: attachment.name.map(Arc::new),
            },
        };
        budget
            .transcript_media
            .push((origin.tool_call_id.to_owned(), projected_media));
        parts.push(ContentPart::Text {
            text: Arc::new(caption),
        });
        parts.push(media_part);
    }
    (parts, withheld)
}

#[cfg(feature = "tui-test-support")]
#[doc(hidden)]
pub async fn prepare_read_result_for_tui_test(
    result: crate::tool::StructuredToolResult,
    capabilities: MediaCapabilities,
    store: &dyn crate::context::ContextArtifactStore,
    session_id: &str,
    turn_index: usize,
    tool_call_id: &str,
) -> Result<(Vec<ContentPart>, Vec<crate::protocol::core::MediaPartDto>), String> {
    if result
        .provenance
        .as_ref()
        .map(|provenance| provenance.implementation.as_str())
        != Some("read")
    {
        return Err("expected a structured result from the read tool".to_owned());
    }
    let mut budget = MediaBudget::default();
    let (parts, withheld) = prepare_tool_attachments(
        result.attachments,
        capabilities,
        &mut budget,
        store,
        true,
        AttachmentOrigin {
            session_id,
            turn_index,
            tool_call_id,
            tool_name: "read",
        },
    )
    .await;
    if !withheld.is_empty() {
        return Err(withheld.join("; "));
    }
    let media = budget
        .transcript_media
        .into_iter()
        .map(|(_, part)| part)
        .collect::<Vec<_>>();
    if media.len() != 1 {
        return Err(format!(
            "expected one prepared media part, got {}",
            media.len()
        ));
    }
    Ok((parts, media))
}

impl crate::agent::r#loop::AgentLoop {
    pub(super) async fn prepare_tool_result_media(
        &mut self,
        capabilities: MediaCapabilities,
        tool_calls: &[crate::provider::ToolCall],
        tool_results: &mut [(
            String,
            crate::agent::progress_recovery::ToolExecutionOutcome,
        )],
    ) -> (std::collections::HashMap<String, String>, Vec<ContentPart>) {
        let storage_enabled = self.services.projection_config.artifact_store_enabled;
        let store = self.services.artifact_store.clone();
        let session_id = self.session_id.clone();
        let turn_index = self.state.turn_count;
        let mut notices = std::collections::HashMap::new();
        let mut parts = Vec::new();

        for (tool_call_id, outcome) in tool_results.iter_mut() {
            if outcome.attachments.is_empty() {
                continue;
            }
            let attachments = std::mem::take(&mut outcome.attachments);
            let tool_name = tool_calls
                .iter()
                .find(|call| call.id.as_str() == tool_call_id.as_str())
                .map(|call| call.name.to_string())
                .unwrap_or_default();
            let (mut result_parts, withheld) = prepare_tool_attachments(
                attachments,
                capabilities,
                &mut self.media_budget,
                store.as_ref(),
                storage_enabled,
                AttachmentOrigin {
                    session_id: &session_id,
                    turn_index,
                    tool_call_id,
                    tool_name: &tool_name,
                },
            )
            .await;
            parts.append(&mut result_parts);
            if !withheld.is_empty() {
                notices.insert(tool_call_id.clone(), withheld.join("\n"));
            }
        }

        (notices, parts)
    }
}

fn annotate_browser_report_withheld_attachments(text: &str, notice: &str) -> String {
    let mut report = text.to_owned();
    for line in notice.lines() {
        let Some((name, suffix)) = line
            .strip_prefix("image '")
            .and_then(|rest| rest.split_once('\''))
        else {
            continue;
        };
        let reason = suffix.strip_prefix(" withheld: ").or_else(|| {
            suffix
                .strip_prefix(" withheld at ")
                .and_then(|rest| rest.split_once(": ").map(|(_, reason)| reason))
        });
        let Some(reason) = reason else {
            continue;
        };
        let attachment = format!("  screenshot attachment: {name}");
        if report.lines().any(|line| line == attachment.as_str()) {
            report = report.replace(&attachment, &format!("{attachment}; withheld: {reason}"));
        }
    }
    report
}

pub(crate) fn append_withheld_notice(text: &str, notice: Option<&str>) -> String {
    let Some(notice) = notice else {
        return text.to_owned();
    };
    let report = annotate_browser_report_withheld_attachments(text, notice);
    if report.is_empty() {
        format!("Media withheld:\n{notice}")
    } else {
        format!("{report}\n\nMedia withheld:\n{notice}")
    }
}

pub(crate) fn media_user_message(parts: Vec<ContentPart>) -> Option<crate::provider::Message> {
    (!parts.is_empty()).then_some(crate::provider::Message::User { content: parts })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_text_is_unchanged_unless_a_withheld_notice_is_appended() {
        let text = "result bytes stay as written\n";
        assert_eq!(append_withheld_notice(text, None), text.to_owned());

        let notice = "image 'picture.png' withheld: Unknown";
        assert_eq!(
            append_withheld_notice(text, Some(notice)),
            format!("{text}\n\nMedia withheld:\n{notice}")
        );
    }

    #[test]
    fn withheld_browser_image_reason_is_added_to_its_report_row() {
        let text = concat!(
            "Browser review: passed (0 failed, 0 unmeasured)\n",
            "- desktop 1280x800: pass\n",
            "  screenshot attachment: browser-desktop-1280x800.png\n",
            "- mobile 375x812: pass\n",
            "  screenshot attachment: browser-mobile-375x812.png"
        );
        let notice = "image 'browser-desktop-1280x800.png' withheld at ctx://tool/attachment: capability is Unknown";

        let rendered = append_withheld_notice(text, Some(notice));

        assert!(rendered.contains(
            "screenshot attachment: browser-desktop-1280x800.png; withheld: capability is Unknown"
        ));
        assert!(rendered.contains("screenshot attachment: browser-mobile-375x812.png\n"));
        assert!(rendered.contains("Media withheld:\nimage 'browser-desktop-1280x800.png'"));
    }

    fn document(size: usize) -> ToolAttachment {
        ToolAttachment {
            kind: MediaKind::Document,
            media_type: "application/pdf".to_owned(),
            bytes: vec![0; size],
            name: None,
        }
    }

    #[test]
    fn per_result_and_turn_attachment_caps_are_enforced() {
        let mut budget = MediaBudget::default();
        for index in 0..MAX_ATTACHMENTS_PER_RESULT {
            assert!(prepare_attachment(document(1), index, &mut budget).is_ok());
        }
        assert!(prepare_attachment(
            document(1),
            MAX_ATTACHMENTS_PER_RESULT,
            &mut MediaBudget::default()
        )
        .is_err());
        assert!(prepare_attachment(document(1), 0, &mut budget).is_err());
    }

    #[test]
    fn per_attachment_and_turn_byte_caps_are_enforced() {
        let oversized = document(MAX_MEDIA_BYTES_PER_ATTACHMENT + 1);
        assert!(prepare_attachment(oversized, 0, &mut MediaBudget::default()).is_err());
        let mut budget = MediaBudget {
            attachments: 0,
            bytes: MAX_MEDIA_BYTES_PER_TURN - 1,
            transcript_media: Vec::new(),
        };
        assert!(prepare_attachment(document(2), 0, &mut budget).is_err());
    }

    #[test]
    fn a_4000_pixel_image_is_downscaled_and_keeps_original_dimensions() {
        use image::ImageEncoder;

        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(
                &vec![128; 4_000 * 2 * 4],
                4_000,
                2,
                image::ColorType::Rgba8.into(),
            )
            .expect("encode oversized PNG");
        let prepared = prepare_attachment(
            ToolAttachment {
                kind: MediaKind::Image,
                media_type: "image/png".to_owned(),
                bytes,
                name: Some("wide.png".to_owned()),
            },
            0,
            &mut MediaBudget::default(),
        )
        .expect("bounded image is accepted");
        assert!(prepared.resized);
        assert_eq!(prepared.original_width, Some(4_000));
        assert_eq!(prepared.original_height, Some(2));
        assert_eq!(prepared.width, Some(MAX_IMAGE_LONG_EDGE));
        assert_eq!(prepared.height, Some(1));
    }

    #[tokio::test]
    async fn stores_four_supported_attachments_and_names_the_fifth_withheld() {
        use crate::context::ContextArtifactStore;

        let store = crate::context::InMemoryArtifactStore::new();
        let attachments = (1..=5)
            .map(|index| ToolAttachment {
                kind: MediaKind::Document,
                media_type: "application/pdf".to_owned(),
                bytes: vec![index as u8; 8],
                name: Some(format!("document-{index}.pdf")),
            })
            .collect();
        let capabilities = MediaCapabilities {
            document: MediaSupport::Supported,
            ..MediaCapabilities::default()
        };
        let (parts, withheld) = prepare_tool_attachments(
            attachments,
            capabilities,
            &mut MediaBudget::default(),
            &store,
            true,
            AttachmentOrigin {
                session_id: "media-test-session",
                turn_index: 7,
                tool_call_id: "tool-call-1",
                tool_name: "read",
            },
        )
        .await;
        assert_eq!(parts.len(), 8);
        assert_eq!(
            parts
                .iter()
                .filter(|part| matches!(part, ContentPart::Document { .. }))
                .count(),
            4
        );
        assert_eq!(withheld.len(), 1);
        assert!(withheld[0].contains("document-5.pdf"));

        let artifacts = store.list_recent("media-test-session", 10).await.unwrap();
        assert_eq!(artifacts.len(), 4);
        for artifact in artifacts {
            let stored = store
                .get_media_bytes(&artifact.handle)
                .await
                .unwrap()
                .expect("media bytes resolve through the artifact handle");
            assert_eq!(stored.len(), 8);
        }
    }

    #[tokio::test]
    async fn unknown_capability_withholds_media_and_names_its_handle() {
        use crate::context::ContextArtifactStore;

        let store = crate::context::InMemoryArtifactStore::new();
        let (parts, withheld) = prepare_tool_attachments(
            vec![ToolAttachment {
                kind: MediaKind::Document,
                media_type: "application/pdf".to_owned(),
                bytes: vec![9, 8, 7],
                name: Some("guide.pdf".to_owned()),
            }],
            MediaCapabilities::default(),
            &mut MediaBudget::default(),
            &store,
            true,
            AttachmentOrigin {
                session_id: "media-test-session",
                turn_index: 8,
                tool_call_id: "tool-call-2",
                tool_name: "read",
            },
        )
        .await;
        assert!(parts.is_empty());
        assert_eq!(withheld.len(), 1);
        assert!(withheld[0].contains("document 'guide.pdf'"));
        assert!(withheld[0].contains("ctx://tool/"));
        assert!(withheld[0].contains("Unknown"));
        let artifacts = store.list_recent("media-test-session", 10).await.unwrap();
        assert_eq!(artifacts.len(), 1);
        assert!(store
            .get_media_bytes(&artifacts[0].handle)
            .await
            .unwrap()
            .is_some());
    }

    #[test]
    fn one_media_message_follows_the_tool_batch_and_contains_all_parts() {
        let mut messages = vec![
            crate::provider::Message::Tool {
                tool_call_id: String::from("tool-call-1").into(),
                content: String::from("first result").into(),
            },
            crate::provider::Message::Tool {
                tool_call_id: String::from("tool-call-2").into(),
                content: String::from("second result").into(),
            },
        ];
        let parts = vec![
            ContentPart::Text {
                text: Arc::new(String::from("[document one]")),
            },
            ContentPart::Document {
                data: Arc::new(String::from("cGRmMQ==")),
                media_type: Arc::new(String::from("application/pdf")),
                name: Some(Arc::new(String::from("one.pdf"))),
            },
            ContentPart::Text {
                text: Arc::new(String::from("[document two]")),
            },
            ContentPart::Document {
                data: Arc::new(String::from("cGRmMg==")),
                media_type: Arc::new(String::from("application/pdf")),
                name: Some(Arc::new(String::from("two.pdf"))),
            },
        ];
        messages.push(media_user_message(parts).expect("nonempty media message"));
        assert_eq!(messages.len(), 3);
        assert!(matches!(messages[0], crate::provider::Message::Tool { .. }));
        assert!(matches!(messages[1], crate::provider::Message::Tool { .. }));
        match &messages[2] {
            crate::provider::Message::User { content } => assert_eq!(content.len(), 4),
            other => panic!("expected the single trailing media message, got {other:?}"),
        }
        assert!(media_user_message(Vec::new()).is_none());
    }
}
