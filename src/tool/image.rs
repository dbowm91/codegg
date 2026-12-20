use async_trait::async_trait;
use eggfetch_core::{Client, Timeout};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::ToolError;
use crate::provider::MediaKind;
use crate::security::ssrf::{revalidate_dns, validate_host_ip};
use crate::tool::backend::ToolAttachment;
use crate::tool::{Tool, ToolCategory};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageData {
    pub url: Option<String>,
    pub b64_json: Option<String>,
    pub revised_prompt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageResponse {
    pub created: u64,
    pub data: Vec<ImageData>,
}

pub struct ImageTool {
    client: Client,
    api_key: Option<String>,
    base_url: String,
}

impl ImageTool {
    fn response_result(
        data: Vec<ImageData>,
    ) -> Result<crate::tool::StructuredToolResult, ToolError> {
        let mut lines = Vec::with_capacity(data.len() + 1);
        lines.push(format!("Generated {} image(s).", data.len()));
        let mut result = crate::tool::StructuredToolResult::legacy("image", String::new());
        for (index, image) in data.into_iter().enumerate() {
            if let Some(encoded) = image.b64_json {
                let bytes = base64::Engine::decode(
                    &base64::engine::general_purpose::STANDARD,
                    encoded.as_bytes(),
                )
                .map_err(|_| {
                    ToolError::Format("image response contained invalid encoded data".into())
                })?;
                let decoded = image::load_from_memory(&bytes).map_err(|_| {
                    ToolError::Format("generated image could not be decoded".into())
                })?;
                let media_type =
                    if image::guess_format(&bytes).ok() == Some(image::ImageFormat::Jpeg) {
                        "image/jpeg"
                    } else {
                        "image/png"
                    };
                lines.push(format!(
                    "Image {}: {} {}x{}, {} bytes.",
                    index + 1,
                    media_type,
                    decoded.width(),
                    decoded.height(),
                    bytes.len()
                ));
                result.attachments.push(ToolAttachment {
                    kind: MediaKind::Image,
                    media_type: media_type.to_owned(),
                    bytes,
                    name: Some(format!("generated-image-{}", index + 1)),
                });
            } else if let Some(url) = image.url {
                lines.push(format!("Image {} URL: {}", index + 1, url));
            } else {
                lines.push(format!(
                    "Image {}: no image data or URL returned.",
                    index + 1
                ));
            }
        }
        result.output = lines.join("\n");
        Ok(result)
    }

    pub fn new() -> Self {
        Self {
            client: crate::http_client::ordinary_http_client_builder(Timeout::from_secs(120))
                .build(),
            api_key: std::env::var("OPENAI_API_KEY").ok(),
            base_url: "https://api.openai.com/v1/images/generations".to_string(),
        }
    }

    pub fn with_api_key(mut self, key: String) -> Self {
        self.api_key = Some(key);
        self
    }
}

impl Default for ImageTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for ImageTool {
    fn remote_class(&self) -> crate::tool::RemoteToolClass {
        crate::tool::RemoteToolClass::CoordinatorOnly
    }

    fn name(&self) -> &str {
        "image"
    }

    fn description(&self) -> &str {
        "Generate images using OpenAI's DALL-E model. Requires OPENAI_API_KEY; if missing: export OPENAI_API_KEY=... (or codegg auth set-key openai); run codegg doctor; see /connect and docs/providers.md."
    }

    fn parameters(&self) -> serde_json::Value {
        json!({
            "type": "object",
            "properties": {
                "prompt": {
                    "type": "string",
                    "description": "A text description of the desired image(s). The maximum length is 4000 characters for DALL-E 3."
                },
                "model": {
                    "type": "string",
                    "description": "The model to use for image generation (default: dall-e-3)"
                },
                "size": {
                    "type": "string",
                    "description": "The size of the generated images (e.g., 1024x1024 for DALL-E 3)"
                },
                "quality": {
                    "type": "string",
                    "description": "The quality of the image (standard or hd for DALL-E 3)"
                },
                "n": {
                    "type": "number",
                    "description": "The number of images to generate (default: 1)"
                },
                "validate_only": {
                    "type": "boolean",
                    "description": "Keyless preview: validate params and return the request shape without POSTing (default: false)"
                }
            },
            "required": ["prompt"]
        })
    }

    fn category(&self) -> ToolCategory {
        ToolCategory::Mutating
    }

    /// Specialist image generation is deferred; discover via `tool_search`.
    fn defer_loading(&self) -> bool {
        crate::tool::disclosure::is_deferred_by_default(self.name())
    }

    async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError> {
        Ok(self.execute_structured(input, None).await?.output)
    }

    async fn execute_structured(
        &self,
        input: serde_json::Value,
        _ctx: Option<crate::tool::backend::ToolExecutionContext>,
    ) -> Result<crate::tool::StructuredToolResult, ToolError> {
        let validate_only = input
            .get("validate_only")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let prompt = input["prompt"]
            .as_str()
            .ok_or_else(|| ToolError::Execution("missing 'prompt' parameter".to_string()))?;
        if prompt.len() > 4000 {
            return Err(ToolError::Execution(
                "prompt exceeds 4000 characters".to_string(),
            ));
        }
        if validate_only {
            return Ok(crate::tool::StructuredToolResult::legacy(
                "image",
                format!(
                    "validate_only: prompt ({} chars), model {}, size {}, quality {}, n {} — no POST made",
                    prompt.chars().count(),
                    input["model"].as_str().unwrap_or("dall-e-3"),
                    input["size"].as_str().unwrap_or("1024x1024"),
                    input["quality"].as_str().unwrap_or("standard"),
                    input["n"].as_u64().unwrap_or(1)
                ),
            ));
        }
        let api_key = self
            .api_key
            .as_ref()
            .ok_or_else(|| ToolError::Execution("OPENAI_API_KEY not set. export OPENAI_API_KEY=... (or codegg auth set-key openai); run codegg doctor; see /connect and docs/providers.md.".to_string()))?;

        let parsed_url = url::Url::parse(&self.base_url)
            .map_err(|e| ToolError::Execution(format!("invalid base_url: {}", e)))?;

        let host = parsed_url
            .host_str()
            .ok_or_else(|| ToolError::Execution("base_url must have a host".to_string()))?;
        let port = parsed_url.port().unwrap_or(443);
        let validated_ips = validate_host_ip(host, port)
            .map_err(|e| ToolError::Execution(format!("SSRF protection: {}", e)))?;

        let mut body = serde_json::json!({
            "prompt": prompt,
            "model": input["model"].as_str().unwrap_or("dall-e-3"),
            "n": input["n"].as_u64().unwrap_or(1) as usize,
        });

        if let Some(size) = input["size"].as_str() {
            body["size"] = serde_json::json!(size);
        }

        if let Some(quality) = input["quality"].as_str() {
            body["quality"] = serde_json::json!(quality);
        }

        revalidate_dns(host, port, &validated_ips)
            .map_err(|e| ToolError::Execution(format!("SSRF protection: {}", e)))?;

        let mut response = self
            .client
            .post(&self.base_url)
            .map_err(|e| ToolError::Execution(format!("request build failed: {}", e)))?
            .header("Authorization", &format!("Bearer {}", api_key))
            .header("Content-Type", "application/json")
            .json(&body)
            .map_err(|e| ToolError::Execution(format!("request serialization failed: {}", e)))?
            .send()
            .await
            .map_err(|e| ToolError::Execution(format!("request failed: {}", e)))?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response
                .text()
                .await
                .unwrap_or_else(|_| "unknown error".to_string());
            return Err(ToolError::Execution(format!(
                "API error {}: {}",
                status, text
            )));
        }

        let json: ImageResponse = response
            .json()
            .await
            .map_err(|e| ToolError::Execution(format!("parse failed: {}", e)))?;

        Self::response_result(json.data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn b64_json_becomes_an_image_attachment_without_base64_text() {
        use image::ImageEncoder;

        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(&[0, 255, 0, 255], 1, 1, image::ColorType::Rgba8.into())
            .expect("encode PNG");
        let encoded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &png);
        let result = ImageTool::response_result(vec![ImageData {
            url: None,
            b64_json: Some(encoded),
            revised_prompt: None,
        }])
        .expect("decode image response");
        assert_eq!(result.attachments.len(), 1);
        assert_eq!(result.attachments[0].kind, MediaKind::Image);
        assert!(result.output.contains("1x1"));
        assert!(!result.output.to_ascii_lowercase().contains("base64"));
    }

    #[test]
    fn url_only_response_is_text_and_is_not_attached() {
        let result = ImageTool::response_result(vec![ImageData {
            url: Some("https://example.invalid/image.png".into()),
            b64_json: None,
            revised_prompt: None,
        }])
        .expect("URL-only response");
        assert!(result.attachments.is_empty());
        assert!(result.output.contains("https://example.invalid/image.png"));
    }

    #[tokio::test]
    async fn validate_only_needs_no_key() {
        let tool = ImageTool::new();
        let out = tool
            .execute(serde_json::json!({
                "prompt": "a red square",
                "validate_only": true
            }))
            .await
            .expect("validate_only must not require a key");
        assert!(out.contains("validate_only"), "got: {out}");
        assert!(out.contains("no POST"), "got: {out}");
    }
}
