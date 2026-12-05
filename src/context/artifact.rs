use std::collections::HashMap;
use std::path::{Path, PathBuf};

use async_trait::async_trait;
use hex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    ToolResult,
    CommandOutput,
    ReadResult,
    Diff,
    TestOutput,
    WebFetch,
    Image,
    Audio,
    Video,
    Document,
    /// Bounded exact continuation evidence for recovery references.
    /// Serializes as `continuation_evidence`; old runtimes treat files with
    /// this variant as forward-only data, while the current runtime reads
    /// all historical variants.
    ContinuationEvidence,
}

pub const MAX_MEDIA_ARTIFACT_BYTES: usize = 16_777_216;

/// True for checkpoint-scoped evidence handles (`ctx://evidence/...`).
/// Used to scope deterministic-identity collision checks without paying a
/// full typed parse on every artifact write.
pub fn is_evidence_handle(handle: &str) -> bool {
    handle.starts_with("ctx://evidence/")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContextArtifact {
    pub handle: String,
    pub session_id: String,
    pub turn_index: usize,
    pub tool_call_id: Option<String>,
    pub tool_name: Option<String>,
    pub kind: ArtifactKind,
    pub created_at_ms: i64,
    pub content_hash: String,
    pub redacted_content: String,
    pub raw_bytes_len: usize,
    pub estimated_tokens: usize,
}

#[async_trait]
// Stable >=1.99 flags the #[must_use] injected by the async-trait expansion
// (the desugared future is already must_use). Suppressed at the macro site;
// no behavior change.
#[allow(clippy::double_must_use)]
pub trait ContextArtifactStore: Send + Sync {
    async fn put(&self, artifact: ContextArtifact) -> anyhow::Result<()>;
    async fn get(&self, handle: &str) -> anyhow::Result<Option<ContextArtifact>>;
    async fn list_recent(
        &self,
        session_id: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<ContextArtifact>>;

    async fn put_media_bytes(&self, _handle: &str, _bytes: &[u8]) -> anyhow::Result<()> {
        anyhow::bail!("binary media storage is unsupported by this artifact store")
    }

    async fn get_media_bytes(&self, _handle: &str) -> anyhow::Result<Option<Vec<u8>>> {
        anyhow::bail!("binary media storage is unsupported by this artifact store")
    }
}

pub struct InMemoryArtifactStore {
    inner: tokio::sync::RwLock<HashMap<String, ContextArtifact>>,
    media_bytes: tokio::sync::RwLock<HashMap<String, Vec<u8>>>,
}

impl InMemoryArtifactStore {
    pub fn new() -> Self {
        Self {
            inner: tokio::sync::RwLock::new(HashMap::new()),
            media_bytes: tokio::sync::RwLock::new(HashMap::new()),
        }
    }
}

impl Default for InMemoryArtifactStore {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl ContextArtifactStore for InMemoryArtifactStore {
    async fn put(&self, artifact: ContextArtifact) -> anyhow::Result<()> {
        let mut map = self.inner.write().await;
        // Deterministic evidence identity must converge: the same evidence
        // handle with different backing content fails closed instead of
        // silently overwriting. Tool handles retain historical
        // last-write-wins behavior because they are unique per turn/call.
        if is_evidence_handle(&artifact.handle) {
            if let Some(existing) = map.get(&artifact.handle) {
                if existing.content_hash != artifact.content_hash
                    || existing.redacted_content != artifact.redacted_content
                {
                    anyhow::bail!("context evidence handle collision with different content");
                }
                // Identical content converges idempotently.
                return Ok(());
            }
        }
        map.insert(artifact.handle.clone(), artifact);
        Ok(())
    }

    async fn get(&self, handle: &str) -> anyhow::Result<Option<ContextArtifact>> {
        let map = self.inner.read().await;
        Ok(map.get(handle).cloned())
    }

    async fn list_recent(
        &self,
        session_id: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<ContextArtifact>> {
        let map = self.inner.read().await;
        let mut artifacts: Vec<ContextArtifact> = map
            .values()
            .filter(|a| a.session_id == session_id)
            .cloned()
            .collect();
        artifacts.sort_by_key(|b| std::cmp::Reverse(b.created_at_ms));
        artifacts.truncate(limit);
        Ok(artifacts)
    }

    async fn put_media_bytes(&self, handle: &str, bytes: &[u8]) -> anyhow::Result<()> {
        if handle.is_empty() {
            anyhow::bail!("media artifact handle must not be empty");
        }
        if bytes.len() > MAX_MEDIA_ARTIFACT_BYTES {
            anyhow::bail!("media artifact exceeds the per-attachment byte limit");
        }
        let mut media = self.media_bytes.write().await;
        if let Some(existing) = media.get(handle) {
            if existing.as_slice() != bytes {
                anyhow::bail!("media artifact handle collision with different bytes");
            }
            return Ok(());
        }
        media.insert(handle.to_owned(), bytes.to_vec());
        Ok(())
    }

    async fn get_media_bytes(&self, handle: &str) -> anyhow::Result<Option<Vec<u8>>> {
        Ok(self.media_bytes.read().await.get(handle).cloned())
    }
}

/// A13: bounded retention for `.codegg/context_artifacts` (was unbounded —
/// 33 MB / 4650 files measured). Age/size policy mirrors scratch sweep:
/// 7-day age cap, 100 MB total cap, plus a `--gc` path. Small inline results
/// are not the growth source here (broker only persists over-display); the
/// loop persists every tool output for `context_read`, so the bound lives
/// here where the files do.
pub const MAX_ARTIFACT_AGE_DAYS: i64 = 7;
pub const MAX_ARTIFACT_TOTAL_BYTES: u64 = 100 * 1024 * 1024;

/// Reclaim aged/over-quota artifacts under `base_dir`. Oldest-first; returns
/// reclaimed file count. Never fails the caller — I/O errors stop the sweep.
pub fn gc_context_artifacts_dir(base_dir: &Path, now_ms: i64) -> usize {
    let Ok(entries) = std::fs::read_dir(base_dir) else {
        return 0;
    };
    let mut files: Vec<(PathBuf, i64, u64)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let extension = path.extension().and_then(|e| e.to_str());
        let is_media_payload = extension == Some("media");
        if extension != Some("json") && !is_media_payload {
            continue;
        }
        let Ok(meta) = path.metadata() else {
            continue;
        };
        let age_ms = now_ms.saturating_sub(
            meta.modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
                .unwrap_or(now_ms),
        );
        // Metadata records carry their exact timestamp in JSON. Binary media
        // sidecars use mtime, which is sufficient for the same bounded sweep.
        let created_ms = if is_media_payload {
            now_ms - age_ms
        } else {
            std::fs::read(&path)
                .ok()
                .and_then(|b| serde_json::from_slice::<ContextArtifact>(&b).ok())
                .map(|a| a.created_at_ms)
                .unwrap_or(now_ms - age_ms)
        };
        files.push((path, created_ms, meta.len()));
    }
    files.sort_by_key(|(_, created, _)| *created);
    let cutoff = now_ms - MAX_ARTIFACT_AGE_DAYS * 24 * 60 * 60 * 1000;
    let mut reclaimed = 0;
    let mut total: u64 = files.iter().map(|(_, _, len)| *len).sum();
    for (path, created, len) in files {
        let aged = created < cutoff;
        let over_quota = total > MAX_ARTIFACT_TOTAL_BYTES;
        if !aged && !over_quota {
            continue;
        }
        if std::fs::remove_file(&path).is_ok() {
            reclaimed += 1;
            total = total.saturating_sub(len);
        }
    }
    reclaimed
}

/// Workspace-local artifact store used by production sessions. Metadata and
/// media sidecars share a stable handle and retention sweep.
///
/// F20: the `write` tool's large-overwrite sidecar (`<path>.bak`) is a
/// filesystem recovery path, not an artifact-store version: the artifact
/// store keeps bounded *projections* of tool output (capped JSON records),
/// never full file bodies, so it cannot reconstruct an overwritten document.
/// A caller that needs a restorable version must keep its own copy (the
/// `.bak` sidecar) rather than reading it back through a handle.
pub struct FileArtifactStore {
    base_dir: PathBuf,
}

impl FileArtifactStore {
    pub fn new(workspace_root: impl AsRef<Path>) -> Self {
        Self {
            base_dir: workspace_root
                .as_ref()
                .join(".codegg")
                .join("context_artifacts"),
        }
    }

    fn path_for(&self, handle: &str) -> PathBuf {
        self.base_dir
            .join(format!("{}.json", stable_hash_hex(handle)))
    }

    fn media_path_for(&self, handle: &str) -> PathBuf {
        self.base_dir
            .join(format!("{}.media", stable_hash_hex(handle)))
    }
}

#[async_trait]
impl ContextArtifactStore for FileArtifactStore {
    async fn put(&self, artifact: ContextArtifact) -> anyhow::Result<()> {
        const MAX_ARTIFACT_BYTES: usize = 10 * 1024 * 1024;
        let bytes = serde_json::to_vec(&artifact)?;
        if bytes.len() > MAX_ARTIFACT_BYTES {
            anyhow::bail!("context artifact exceeds bounded storage size");
        }
        tokio::fs::create_dir_all(&self.base_dir).await?;
        let target = self.path_for(&artifact.handle);
        // Deterministic evidence identity must converge on identical
        // content. Concurrent writers to the same `ctx://evidence/...`
        // handle with different bodies fail closed rather than overwriting
        // silently. Identical rewrites converge idempotently.
        if is_evidence_handle(&artifact.handle) && target.exists() {
            let existing_bytes = tokio::fs::read(&target).await?;
            if let Ok(existing) = serde_json::from_slice::<ContextArtifact>(&existing_bytes) {
                if existing.handle == artifact.handle {
                    if existing.content_hash != artifact.content_hash
                        || existing.redacted_content != artifact.redacted_content
                    {
                        anyhow::bail!("context evidence handle collision with different content");
                    }
                    return Ok(());
                }
            }
        }
        let temporary = self.base_dir.join(format!(".{}.tmp", uuid::Uuid::new_v4()));
        tokio::fs::write(&temporary, bytes).await?;
        if let Err(error) = tokio::fs::rename(&temporary, &target).await {
            let _ = tokio::fs::remove_file(&temporary).await;
            return Err(error.into());
        }
        Ok(())
    }

    async fn get(&self, handle: &str) -> anyhow::Result<Option<ContextArtifact>> {
        let path = self.path_for(handle);
        if !path.exists() {
            return Ok(None);
        }
        let metadata = path.symlink_metadata()?;
        if metadata.file_type().is_symlink() || metadata.len() > 10 * 1024 * 1024 {
            anyhow::bail!("context artifact path is invalid or oversized");
        }
        let artifact: ContextArtifact = serde_json::from_slice(&tokio::fs::read(path).await?)?;
        if artifact.handle != handle {
            anyhow::bail!("context artifact handle mismatch");
        }
        Ok(Some(artifact))
    }

    async fn list_recent(
        &self,
        session_id: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<ContextArtifact>> {
        let limit = limit.min(256);
        let Ok(mut entries) = tokio::fs::read_dir(&self.base_dir).await else {
            return Ok(Vec::new());
        };
        let mut artifacts = Vec::new();
        while let Some(entry) = entries.next_entry().await? {
            let path = entry.path();
            let metadata = path.symlink_metadata()?;
            if metadata.file_type().is_symlink() || metadata.len() > 10 * 1024 * 1024 {
                continue;
            }
            let Ok(artifact) =
                serde_json::from_slice::<ContextArtifact>(&tokio::fs::read(&path).await?)
            else {
                continue;
            };
            if artifact.session_id == session_id {
                artifacts.push(artifact);
            }
        }
        artifacts.sort_by_key(|artifact| std::cmp::Reverse(artifact.created_at_ms));
        artifacts.truncate(limit);
        Ok(artifacts)
    }

    async fn put_media_bytes(&self, handle: &str, bytes: &[u8]) -> anyhow::Result<()> {
        use tokio::io::AsyncWriteExt;

        if handle.is_empty() {
            anyhow::bail!("media artifact handle must not be empty");
        }
        if bytes.len() > MAX_MEDIA_ARTIFACT_BYTES {
            anyhow::bail!("media artifact exceeds the per-attachment byte limit");
        }
        tokio::fs::create_dir_all(&self.base_dir).await?;
        let target = self.media_path_for(handle);
        match tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .await
        {
            Ok(mut file) => {
                if let Err(error) = file.write_all(bytes).await {
                    let _ = tokio::fs::remove_file(&target).await;
                    return Err(error.into());
                }
                if let Err(error) = file.sync_all().await {
                    let _ = tokio::fs::remove_file(&target).await;
                    return Err(error.into());
                }
                Ok(())
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                let metadata = tokio::fs::symlink_metadata(&target).await?;
                if metadata.file_type().is_symlink()
                    || !metadata.is_file()
                    || metadata.len() > MAX_MEDIA_ARTIFACT_BYTES as u64
                {
                    anyhow::bail!("media artifact path is invalid or oversized");
                }
                let existing = tokio::fs::read(&target).await?;
                if existing == bytes {
                    Ok(())
                } else {
                    anyhow::bail!("media artifact handle collision with different bytes");
                }
            }
            Err(error) => Err(error.into()),
        }
    }

    async fn get_media_bytes(&self, handle: &str) -> anyhow::Result<Option<Vec<u8>>> {
        let path = self.media_path_for(handle);
        let metadata = match tokio::fs::symlink_metadata(&path).await {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        if metadata.file_type().is_symlink()
            || !metadata.is_file()
            || metadata.len() > MAX_MEDIA_ARTIFACT_BYTES as u64
        {
            anyhow::bail!("media artifact path is invalid or oversized");
        }
        let bytes = tokio::fs::read(path).await?;
        if bytes.len() > MAX_MEDIA_ARTIFACT_BYTES {
            anyhow::bail!("media artifact exceeds the per-attachment byte limit");
        }
        Ok(Some(bytes))
    }
}

pub fn estimate_tokens(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    let word_count = text.split_whitespace().count();
    if word_count > 0 {
        ((word_count as f64) * 1.3).ceil() as usize
    } else {
        text.len() / 4
    }
}

pub fn compute_content_hash(content: &str) -> String {
    format!("{:x}", Sha256::digest(content.as_bytes()))
}

/// Stable full SHA-256 hex (64 lowercase chars) over arbitrary input bytes.
/// This is the common primitive for cache-aware context hashes (content, block ids, tool defs).
pub fn stable_hash_hex(input: impl AsRef<[u8]>) -> String {
    hex::encode(Sha256::digest(input.as_ref()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::handle::ContextHandle;

    #[test]
    fn test_build_handle_checked_valid() {
        let handle = ContextHandle::build_tool("sess123", 5, "call_abc").unwrap();
        assert_eq!(handle, "ctx://tool/sess123/5/call_abc");
    }

    #[test]
    fn test_build_handle_checked_special_chars() {
        let handle = ContextHandle::build_tool("s-1", 0, "c").unwrap();
        assert_eq!(handle, "ctx://tool/s-1/0/c");
    }

    #[test]
    fn test_build_handle_rejects_whitespace_in_session() {
        let err = ContextHandle::build_tool("s 1", 0, "c1").unwrap_err();
        assert!(matches!(
            err,
            crate::context::handle::ContextHandleError::UnsafeSegment {
                field: "session_id",
                ..
            }
        ));
    }

    #[test]
    fn test_build_handle_rejects_slash_in_tool_call_id() {
        let err = ContextHandle::build_tool("s1", 0, "c/1").unwrap_err();
        assert!(matches!(
            err,
            crate::context::handle::ContextHandleError::UnsafeSegment {
                field: "tool_call_id",
                ..
            }
        ));
    }

    #[test]
    fn test_estimate_tokens_empty() {
        assert_eq!(estimate_tokens(""), 0);
    }

    #[test]
    fn test_estimate_tokens_whitespace_only() {
        assert_eq!(estimate_tokens("   "), 0);
    }

    #[test]
    fn test_estimate_tokens_single_word() {
        assert_eq!(estimate_tokens("hello"), 2);
    }

    #[test]
    fn test_estimate_tokens_multiple_words() {
        let tokens = estimate_tokens("hello world foo bar");
        assert!((5..=7).contains(&tokens));
    }

    #[test]
    fn test_estimate_tokens_long_text() {
        let text = "the quick brown fox jumps over the lazy dog";
        let tokens = estimate_tokens(text);
        assert!((10..=15).contains(&tokens));
    }

    #[test]
    fn test_compute_content_hash_deterministic() {
        let h1 = compute_content_hash("hello");
        let h2 = compute_content_hash("hello");
        assert_eq!(h1, h2);
    }

    #[test]
    fn test_compute_content_hash_different() {
        let h1 = compute_content_hash("hello");
        let h2 = compute_content_hash("world");
        assert_ne!(h1, h2);
    }

    #[test]
    fn test_stable_hash_hex_stable_across_calls() {
        let h1 = stable_hash_hex("hello world");
        let h2 = stable_hash_hex("hello world");
        assert_eq!(h1, h2);
        assert_eq!(h1.len(), 64);
    }

    #[test]
    fn test_stable_hash_hex_known_sha256_vector() {
        // SHA-256("hello") must match this exact lowercase hex (64 chars)
        let h = stable_hash_hex("hello");
        assert_eq!(
            h,
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
        assert_eq!(h.len(), 64);
    }

    #[test]
    fn test_compute_content_hash_changes_with_text() {
        let h1 = compute_content_hash("foo bar baz");
        let h2 = compute_content_hash("different text here");
        assert_ne!(h1, h2);
        assert_eq!(h1.len(), 64);
        assert_eq!(h2.len(), 64);
    }

    #[test]
    fn test_artifact_kind_serde() {
        let kind = ArtifactKind::ToolResult;
        let json = serde_json::to_string(&kind).unwrap();
        assert_eq!(json, "\"tool_result\"");
        let deserialized: ArtifactKind = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized, ArtifactKind::ToolResult);
    }

    #[test]
    fn test_artifact_kind_all_variants() {
        let variants = vec![
            ArtifactKind::ToolResult,
            ArtifactKind::CommandOutput,
            ArtifactKind::ReadResult,
            ArtifactKind::Diff,
            ArtifactKind::TestOutput,
            ArtifactKind::WebFetch,
            ArtifactKind::Image,
            ArtifactKind::Audio,
            ArtifactKind::Video,
            ArtifactKind::Document,
            ArtifactKind::ContinuationEvidence,
        ];
        for variant in variants {
            let json = serde_json::to_string(&variant).unwrap();
            let back: ArtifactKind = serde_json::from_str(&json).unwrap();
            assert_eq!(back, variant);
        }
    }

    #[test]
    fn test_continuation_evidence_kind_wire_name() {
        let json = serde_json::to_string(&ArtifactKind::ContinuationEvidence).unwrap();
        assert_eq!(json, "\"continuation_evidence\"");
    }

    #[test]
    fn test_old_artifact_json_remains_deserializable() {
        // Older records without the new variant must still decode.
        let json = r#"{"handle":"ctx://tool/s1/0/c1","session_id":"s1","turn_index":0,"tool_call_id":"c1","tool_name":"bash","kind":"tool_result","created_at_ms":1000,"content_hash":"abc","redacted_content":"out","raw_bytes_len":3,"estimated_tokens":1}"#;
        let back: ContextArtifact = serde_json::from_str(json).unwrap();
        assert_eq!(back.kind, ArtifactKind::ToolResult);
    }

    #[test]
    fn test_context_artifact_roundtrip() {
        let artifact = ContextArtifact {
            handle: "ctx://tool/s1/0/c1".into(),
            session_id: "s1".into(),
            turn_index: 0,
            tool_call_id: Some("c1".into()),
            tool_name: Some("bash".into()),
            kind: ArtifactKind::ToolResult,
            created_at_ms: 1000,
            content_hash: "abc123".into(),
            redacted_content: "output".into(),
            raw_bytes_len: 6,
            estimated_tokens: 2,
        };
        let json = serde_json::to_string(&artifact).unwrap();
        let back: ContextArtifact = serde_json::from_str(&json).unwrap();
        assert_eq!(back.handle, artifact.handle);
        assert_eq!(back.session_id, artifact.session_id);
        assert_eq!(back.kind, artifact.kind);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_in_memory_store_put_and_get() {
        let store = InMemoryArtifactStore::new();
        let artifact = ContextArtifact {
            handle: "ctx://tool/s1/0/c1".into(),
            session_id: "s1".into(),
            turn_index: 0,
            tool_call_id: Some("c1".into()),
            tool_name: Some("bash".into()),
            kind: ArtifactKind::ToolResult,
            created_at_ms: 1000,
            content_hash: "abc".into(),
            redacted_content: "output".into(),
            raw_bytes_len: 6,
            estimated_tokens: 2,
        };
        store.put(artifact.clone()).await.unwrap();
        let got = store.get("ctx://tool/s1/0/c1").await.unwrap();
        assert!(got.is_some());
        assert_eq!(got.unwrap().handle, "ctx://tool/s1/0/c1");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn in_memory_media_payload_roundtrips_and_rejects_handle_reuse() {
        let store = InMemoryArtifactStore::new();
        let handle = "ctx://tool/s1/0/c1/media-0";
        let bytes = [0, 255, 17, 128];
        store.put_media_bytes(handle, &bytes).await.unwrap();
        store.put_media_bytes(handle, &bytes).await.unwrap();
        assert_eq!(
            store.get_media_bytes(handle).await.unwrap(),
            Some(bytes.to_vec())
        );

        let error = store
            .put_media_bytes(handle, &[1, 2, 3])
            .await
            .expect_err("a handle must not be rebound to different bytes");
        assert!(error.to_string().contains("collision"));
        assert_eq!(
            store.get_media_bytes(handle).await.unwrap(),
            Some(bytes.to_vec())
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn file_media_payload_survives_store_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let handle = "ctx://tool/s1/7/c7/media-0";
        let bytes = [0, 1, 2, 127, 128, 255];
        {
            let store = FileArtifactStore::new(dir.path());
            store.put_media_bytes(handle, &bytes).await.unwrap();
        }
        {
            let store = FileArtifactStore::new(dir.path());
            assert_eq!(
                store.get_media_bytes(handle).await.unwrap(),
                Some(bytes.to_vec())
            );
            let error = store
                .put_media_bytes(handle, &[9])
                .await
                .expect_err("a durable handle must not be rebound");
            assert!(error.to_string().contains("collision"));
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn media_payload_size_is_bounded_at_one_attachment() {
        let store = InMemoryArtifactStore::new();
        let oversized = vec![0; MAX_MEDIA_ARTIFACT_BYTES + 1];
        let error = store
            .put_media_bytes("ctx://tool/s1/0/c1/media-0", &oversized)
            .await
            .expect_err("one binary artifact may not exceed the configured cap");
        assert!(error.to_string().contains("per-attachment byte limit"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_in_memory_store_get_missing() {
        let store = InMemoryArtifactStore::new();
        let got = store.get("nonexistent").await.unwrap();
        assert!(got.is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_in_memory_store_list_recent() {
        let store = InMemoryArtifactStore::new();
        for i in 0..5 {
            let artifact = ContextArtifact {
                handle: format!("ctx://tool/s1/{i}/c{i}"),
                session_id: "s1".into(),
                turn_index: i,
                tool_call_id: Some(format!("c{i}")),
                tool_name: Some("bash".into()),
                kind: ArtifactKind::ToolResult,
                created_at_ms: (i as i64) * 1000,
                content_hash: "abc".into(),
                redacted_content: "output".into(),
                raw_bytes_len: 6,
                estimated_tokens: 2,
            };
            store.put(artifact).await.unwrap();
        }
        let results = store.list_recent("s1", 3).await.unwrap();
        assert_eq!(results.len(), 3);
        assert_eq!(results[0].turn_index, 4);
        assert_eq!(results[1].turn_index, 3);
        assert_eq!(results[2].turn_index, 2);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_in_memory_store_list_recent_filters_session() {
        let store = InMemoryArtifactStore::new();
        store
            .put(ContextArtifact {
                handle: "ctx://tool/s1/0/c0".into(),
                session_id: "s1".into(),
                turn_index: 0,
                tool_call_id: Some("c0".into()),
                tool_name: None,
                kind: ArtifactKind::ToolResult,
                created_at_ms: 1000,
                content_hash: "abc".into(),
                redacted_content: String::new(),
                raw_bytes_len: 0,
                estimated_tokens: 0,
            })
            .await
            .unwrap();
        store
            .put(ContextArtifact {
                handle: "ctx://tool/s2/0/c0".into(),
                session_id: "s2".into(),
                turn_index: 0,
                tool_call_id: Some("c0".into()),
                tool_name: None,
                kind: ArtifactKind::ToolResult,
                created_at_ms: 2000,
                content_hash: "abc".into(),
                redacted_content: String::new(),
                raw_bytes_len: 0,
                estimated_tokens: 0,
            })
            .await
            .unwrap();
        let results = store.list_recent("s1", 10).await.unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].session_id, "s1");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_in_memory_store_overwrite() {
        let store = InMemoryArtifactStore::new();
        store
            .put(ContextArtifact {
                handle: "ctx://tool/s1/0/c0".into(),
                session_id: "s1".into(),
                turn_index: 0,
                tool_call_id: Some("c0".into()),
                tool_name: Some("bash".into()),
                kind: ArtifactKind::ToolResult,
                created_at_ms: 1000,
                content_hash: "abc".into(),
                redacted_content: "old".into(),
                raw_bytes_len: 3,
                estimated_tokens: 1,
            })
            .await
            .unwrap();
        store
            .put(ContextArtifact {
                handle: "ctx://tool/s1/0/c0".into(),
                session_id: "s1".into(),
                turn_index: 0,
                tool_call_id: Some("c0".into()),
                tool_name: Some("bash".into()),
                kind: ArtifactKind::ToolResult,
                created_at_ms: 2000,
                content_hash: "def".into(),
                redacted_content: "new".into(),
                raw_bytes_len: 3,
                estimated_tokens: 1,
            })
            .await
            .unwrap();
        let got = store.get("ctx://tool/s1/0/c0").await.unwrap().unwrap();
        assert_eq!(got.redacted_content, "new");
    }

    // --- Phase 3: Failing mock store ---

    struct FailingStore;

    #[async_trait]
    impl ContextArtifactStore for FailingStore {
        async fn put(&self, _artifact: ContextArtifact) -> anyhow::Result<()> {
            anyhow::bail!("simulated store failure")
        }
        async fn get(&self, _handle: &str) -> anyhow::Result<Option<ContextArtifact>> {
            anyhow::bail!("simulated store failure")
        }
        async fn list_recent(
            &self,
            _session_id: &str,
            _limit: usize,
        ) -> anyhow::Result<Vec<ContextArtifact>> {
            anyhow::bail!("simulated store failure")
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_failing_store_returns_error() {
        let store = FailingStore;
        let artifact = ContextArtifact {
            handle: "ctx://tool/s1/0/c1".into(),
            session_id: "s1".into(),
            turn_index: 0,
            tool_call_id: Some("c1".into()),
            tool_name: Some("bash".into()),
            kind: ArtifactKind::ToolResult,
            created_at_ms: 1000,
            content_hash: "abc".into(),
            redacted_content: "output".into(),
            raw_bytes_len: 6,
            estimated_tokens: 2,
        };
        let result = store.put(artifact).await;
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("simulated store failure"));
    }

    #[test]
    fn test_estimate_tokens_paragraph() {
        let text = "This is a longer piece of text that should be used to test the token estimation heuristic. It has many words and should produce a reasonable token count.";
        let tokens = estimate_tokens(text);
        assert!((20..=40).contains(&tokens));
    }

    fn evidence_artifact(handle: &str, session_id: &str, content: &str) -> ContextArtifact {
        ContextArtifact {
            handle: handle.into(),
            session_id: session_id.into(),
            turn_index: 0,
            tool_call_id: None,
            tool_name: None,
            kind: ArtifactKind::ContinuationEvidence,
            created_at_ms: 1000,
            content_hash: compute_content_hash(content),
            redacted_content: content.into(),
            raw_bytes_len: content.len(),
            estimated_tokens: estimate_tokens(content),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_evidence_write_read_roundtrip() {
        let store = InMemoryArtifactStore::new();
        let handle = "ctx://evidence/s1/ckpt-1/ev-user-0000-abc123";
        store
            .put(evidence_artifact(handle, "s1", "exact steering"))
            .await
            .unwrap();
        let got = store.get(handle).await.unwrap().unwrap();
        assert_eq!(got.kind, ArtifactKind::ContinuationEvidence);
        assert_eq!(got.redacted_content, "exact steering");
        assert_eq!(got.content_hash, compute_content_hash("exact steering"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_evidence_same_content_rewrite_converges() {
        let store = InMemoryArtifactStore::new();
        let handle = "ctx://evidence/s1/ckpt-1/ev-1";
        store
            .put(evidence_artifact(handle, "s1", "same body"))
            .await
            .unwrap();
        // Identical rewrite converges idempotently.
        store
            .put(evidence_artifact(handle, "s1", "same body"))
            .await
            .unwrap();
        let got = store.get(handle).await.unwrap().unwrap();
        assert_eq!(got.redacted_content, "same body");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_evidence_conflicting_content_rejected() {
        let store = InMemoryArtifactStore::new();
        let handle = "ctx://evidence/s1/ckpt-1/ev-1";
        store
            .put(evidence_artifact(handle, "s1", "original body"))
            .await
            .unwrap();
        let err = store
            .put(evidence_artifact(handle, "s1", "different body"))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("collision"));
        // Original preserved.
        let got = store.get(handle).await.unwrap().unwrap();
        assert_eq!(got.redacted_content, "original body");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_file_store_evidence_survives_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let handle = "ctx://evidence/sess-1/ckpt-1/ev-user-0000-deadbeef";
        let content = "restart-durable steering";
        {
            let store = FileArtifactStore::new(dir.path());
            store
                .put(evidence_artifact(handle, "sess-1", content))
                .await
                .unwrap();
        }
        // Destroy and recreate store objects; the handle must still resolve
        // with matching digest and same-session enforcement intact.
        {
            let store = FileArtifactStore::new(dir.path());
            let got = store.get(handle).await.unwrap().unwrap();
            assert_eq!(got.redacted_content, content);
            assert_eq!(got.content_hash, compute_content_hash(content));
            assert_eq!(got.session_id, "sess-1");
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_file_store_evidence_conflict_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let handle = "ctx://evidence/s1/ckpt-1/ev-1";
        let store = FileArtifactStore::new(dir.path());
        store
            .put(evidence_artifact(handle, "s1", "first"))
            .await
            .unwrap();
        let err = store
            .put(evidence_artifact(handle, "s1", "second"))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("collision"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_file_store_tampered_handle_mismatch_rejected() {
        use tokio::io::AsyncWriteExt;
        let dir = tempfile::tempdir().unwrap();
        let handle = "ctx://evidence/s1/ckpt-1/ev-1";
        let store = FileArtifactStore::new(dir.path());
        store
            .put(evidence_artifact(handle, "s1", "original"))
            .await
            .unwrap();
        // Tamper the stored file so its embedded handle no longer matches
        // the lookup handle.
        let path = dir
            .path()
            .join(".codegg")
            .join("context_artifacts")
            .join(format!("{}.json", stable_hash_hex(handle)));
        let mut artifact: ContextArtifact =
            serde_json::from_slice(&tokio::fs::read(&path).await.unwrap()).unwrap();
        artifact.handle = "ctx://evidence/s1/ckpt-1/ev-tampered".to_string();
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&path)
            .await
            .unwrap();
        file.write_all(&serde_json::to_vec(&artifact).unwrap())
            .await
            .unwrap();
        file.shutdown().await.unwrap();
        let err = store.get(handle).await.unwrap_err();
        assert!(err.to_string().contains("mismatch"));
    }

    #[test]
    fn test_is_evidence_handle() {
        assert!(is_evidence_handle("ctx://evidence/s1/ckpt-1/ev-1"));
        assert!(!is_evidence_handle("ctx://tool/s1/0/c1"));
        assert!(!is_evidence_handle("other"));
    }

    #[test]
    fn gc_reclaims_aged_artifacts() {
        let dir = tempfile::tempdir().expect("tmp");
        let old_path = dir.path().join("old.json");
        let stale = serde_json::json!({
            "handle": "ctx://tool/s/0/old",
            "session_id": "s",
            "turn_index": 0,
            "tool_call_id": "old",
            "tool_name": "read",
            "kind": "tool_result",
            "created_at_ms": 1,
            "content_hash": "x",
            "redacted_content": "x",
            "raw_bytes_len": 1,
            "estimated_tokens": 1
        });
        let bytes = serde_json::to_vec(&stale).unwrap();
        std::fs::write(&old_path, &bytes).expect("write old");
        let now_ms = chrono::Utc::now().timestamp_millis();
        let reclaimed = super::gc_context_artifacts_dir(dir.path(), now_ms);
        assert_eq!(reclaimed, 1, "aged file must be reclaimed");
        assert!(!old_path.exists());
    }
}
