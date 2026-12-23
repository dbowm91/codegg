use codegg::agent::media::prepare_read_result_for_tui_test;
use codegg::context::{ArtifactKind, ContextArtifactStore, InMemoryArtifactStore};
use codegg::provider::{ContentPart, MediaCapabilities, MediaSupport};
use codegg::tool::backend::{ToolBackendKind, ToolExecutionContext};
use codegg::tool::read::ReadTool;
use codegg::tool::Tool;
use codegg_tui::components::media_placeholder::MediaPlaceholder;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::Terminal;

fn render_media_frame(media: &codegg::protocol::core::MediaPartDto) -> String {
    let width = 120;
    let height = 2;
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test terminal");
    terminal
        .draw(|frame| {
            frame.render_widget(MediaPlaceholder::new(media), Rect::new(0, 0, width, height));
        })
        .expect("render media placeholder");
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn read_tool_artifact_handle_reaches_rendered_media_placeholder() {
    let root = tempfile::tempdir().expect("workspace fixture");
    let bytes = b"%PDF-1.7\nrendered by read\n";
    std::fs::write(root.path().join("render-guide.pdf"), bytes).expect("write PDF");
    let session_id = "read-media-render";
    let tool_call_id = "read-call-render";
    let mut execution = ToolExecutionContext::with_backend(ToolBackendKind::Native);
    execution.cwd = root.path().to_path_buf();
    execution.session_id = Some(session_id.to_owned());
    execution.turn_id = Some("read-turn-render".to_owned());
    execution.invocation_key = Some(tool_call_id.to_owned());

    let result = ReadTool::new()
        .with_allowed_root(root.path().to_path_buf())
        .execute_structured(
            serde_json::json!({"path": "render-guide.pdf"}),
            Some(execution),
        )
        .await
        .expect("invoke actual read tool");
    assert_eq!(result.attachments.len(), 1);
    assert_eq!(
        result.attachments[0].kind,
        codegg::provider::MediaKind::Document
    );

    let store = InMemoryArtifactStore::new();
    let capabilities = MediaCapabilities {
        document: MediaSupport::Supported,
        ..MediaCapabilities::default()
    };
    let (provider_parts, media_parts) =
        prepare_read_result_for_tui_test(result, capabilities, &store, session_id, 3, tool_call_id)
            .await
            .expect("prepare actual read attachment through production path");
    assert_eq!(provider_parts.len(), 2);
    assert_eq!(media_parts.len(), 1);
    let media = &media_parts[0];
    assert_eq!(media.media_type, "application/pdf");
    assert_eq!(media.name.as_deref(), Some("render-guide.pdf"));
    let Some(ContentPart::Text { text }) = provider_parts.first() else {
        panic!("expected the generated provider-facing media caption");
    };
    assert!(text.contains(&media.handle));

    let stored = store
        .get(&media.handle)
        .await
        .expect("read artifact metadata")
        .expect("read artifact exists");
    assert_eq!(stored.kind, ArtifactKind::Document);
    assert_eq!(stored.tool_name.as_deref(), Some("read"));
    assert_eq!(stored.tool_call_id.as_deref(), Some(tool_call_id));
    assert_eq!(stored.raw_bytes_len, bytes.len());
    assert_eq!(
        store
            .get_media_bytes(&media.handle)
            .await
            .expect("read artifact bytes")
            .as_deref(),
        Some(bytes.as_slice())
    );

    let rendered = render_media_frame(media);
    assert!(rendered.contains("document"), "{rendered}");
    assert!(
        rendered.contains(&media.handle),
        "rendered frame must carry the generated read artifact handle: {rendered}"
    );
}
