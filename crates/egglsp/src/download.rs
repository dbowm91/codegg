use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use tokio::sync::{Mutex, OnceCell};

use eggfetch_core::{Client, Timeout};
use tokio::fs;
use tracing::info;

use super::server::{ArchiveType, DownloadSpec, LspServerDef};
use crate::error::LspError;

pub fn cache_dir() -> std::path::PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(|| std::path::PathBuf::from("/tmp"))
        .join("codegg")
        .join("lsp")
}

pub async fn ensure_server_binary(server: &LspServerDef) -> Result<std::path::PathBuf, LspError> {
    if let Some(path) = find_in_path(server.command).await {
        info!(server = server.id, path = ?path, "found server binary in PATH");
        return Ok(path);
    }

    let cache = cache_dir().join(server.id);
    let binary = cache.join(server.command);

    if tokio::fs::metadata(&binary).await.is_ok() {
        info!(server = server.id, path = ?binary, "found cached server binary");
        return Ok(binary);
    }

    let spec = server.download.as_ref().ok_or_else(|| {
        LspError::ServerNotFound(format!(
            "server '{}' not found in PATH and no download spec",
            server.id
        ))
    })?;

    info!(server = server.id, "downloading server binary");
    download_server(server, spec, &cache).await
}

type PathLookupKey = (String, Option<String>);
type PathLookupCell = Arc<OnceCell<Option<std::path::PathBuf>>>;

static PATH_LOOKUPS: OnceLock<Mutex<HashMap<PathLookupKey, PathLookupCell>>> = OnceLock::new();

fn path_lookup_cache() -> &'static Mutex<HashMap<PathLookupKey, PathLookupCell>> {
    PATH_LOOKUPS.get_or_init(|| Mutex::new(HashMap::new()))
}

async fn find_in_path(cmd: &str) -> Option<std::path::PathBuf> {
    find_in_path_for_path(cmd, std::env::var("PATH").ok()).await
}

/// Find `cmd` on `path_var`, for a profile's command and a configured
/// one: a configured name is found the same way.
pub(crate) async fn find_in_path_for_path(
    cmd: &str,
    path_var: Option<String>,
) -> Option<std::path::PathBuf> {
    let key = (cmd.to_owned(), path_var.clone());
    let lookup = {
        let mut lookups = path_lookup_cache().lock().await;
        lookups
            .entry(key)
            .or_insert_with(|| Arc::new(OnceCell::new()))
            .clone()
    };

    lookup
        .get_or_init(|| async { scan_path_uncached(cmd, path_var.as_deref()).await })
        .await
        .clone()
}

async fn scan_path_uncached(cmd: &str, path_var: Option<&str>) -> Option<std::path::PathBuf> {
    if std::path::Path::new(cmd).is_absolute() {
        let path = std::path::PathBuf::from(cmd);
        return is_executable(&path).await.then_some(path);
    }

    let path_var = path_var?;
    for dir in std::env::split_paths(path_var) {
        let candidate = dir.join(cmd);
        if is_executable(&candidate).await {
            return Some(candidate);
        }
    }
    None
}

#[cfg(unix)]
async fn is_executable(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    tokio::fs::metadata(path)
        .await
        .map(|m| m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
async fn is_executable(path: &std::path::Path) -> bool {
    tokio::fs::metadata(path)
        .await
        .map(|_| true)
        .unwrap_or(false)
}

async fn download_server(
    server: &LspServerDef,
    spec: &DownloadSpec,
    dest: &Path,
) -> Result<std::path::PathBuf, LspError> {
    fs::create_dir_all(dest).await?;

    let url = resolve_url(spec);
    info!(server = server.id, url = %url, "downloading from URL");

    let client = Client::builder()
        .timeout(Timeout::from_secs(30))
        .follow_redirects(true)
        .max_redirects(10)
        .build();
    let mut resp = client
        .get(&url)
        .map_err(|e| LspError::DownloadFailed(format!("failed to build download request: {e}")))?
        .send()
        .await
        .map_err(|e| LspError::DownloadFailed(format!("failed to download {}: {}", url, e)))?;

    if !resp.status().is_success() {
        return Err(LspError::DownloadFailed(format!(
            "download failed with status {}",
            resp.status()
        )));
    }

    let bytes = resp
        .bytes()
        .await
        .map_err(|e| LspError::DownloadFailed(format!("failed to read response body: {}", e)))?;

    let binary_path = match spec.archive_type {
        ArchiveType::Zip => extract_zip(&bytes, dest, spec.binary_name)?,
        ArchiveType::TarGz => extract_tar_gz(&bytes, dest, spec.binary_name)?,
        ArchiveType::TarXz => extract_tar_xz(&bytes, dest, spec.binary_name)?,
        ArchiveType::Raw => {
            let path = dest.join(spec.binary_name);
            fs::write(&path, &bytes).await?;
            path
        }
    };

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&binary_path).await?.permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&binary_path, perms).await?;
    }

    info!(server = server.id, path = ?binary_path, "downloaded server binary");
    Ok(binary_path)
}

fn resolve_url(spec: &DownloadSpec) -> String {
    let arch = std::env::consts::ARCH;
    let os = std::env::consts::OS;

    let arch = match arch {
        "x86_64" => "x86_64",
        "aarch64" => "aarch64",
        "arm" => "arm",
        "arm64" => "aarch64",
        _ => arch,
    };

    let os = match os {
        "linux" => "linux",
        "macos" => "darwin",
        "windows" => "win32",
        _ => os,
    };

    spec.url_template
        .replace("{arch}", arch)
        .replace("{os}", os)
}

/// Lexically validate a path extracted from an archive.
///
/// Only `Normal` and `CurDir` components are allowed. `ParentDir`,
/// `RootDir`, and `Prefix` components are rejected as traversal.
fn validate_archive_member_path(rel: &Path) -> Result<(), String> {
    for component in rel.components() {
        match component {
            std::path::Component::Normal(_) | std::path::Component::CurDir => {}
            std::path::Component::ParentDir
            | std::path::Component::RootDir
            | std::path::Component::Prefix(_) => {
                return Err(format!(
                    "path traversal or absolute component not allowed: {}",
                    rel.display()
                ));
            }
        }
    }
    Ok(())
}

fn extract_zip(
    data: &[u8],
    dest: &Path,
    binary_name: &str,
) -> Result<std::path::PathBuf, LspError> {
    use std::io::Cursor;
    use zip::ZipArchive;

    let dest = dest
        .canonicalize()
        .map_err(|_| LspError::DownloadFailed("invalid destination".into()))?;

    let mut archive = ZipArchive::new(Cursor::new(data))
        .map_err(|e| LspError::DownloadFailed(format!("failed to open zip: {}", e)))?;

    for i in 0..archive.len() {
        let mut file = archive
            .by_index(i)
            .map_err(|e| LspError::DownloadFailed(format!("failed to read zip entry: {}", e)))?;

        // Reject symlink entries up front: copying their target bytes
        // would silently turn an LSP binary into an arbitrary file.
        if file.is_symlink() {
            return Err(LspError::DownloadFailed(format!(
                "symlinks are not allowed in zip archive: {}",
                file.name()
            )));
        }

        let name = file.name().to_string();

        if name.contains(binary_name) || name.ends_with(binary_name) {
            let file_name = std::path::Path::new(&name)
                .file_name()
                .ok_or_else(|| LspError::DownloadFailed("invalid zip entry name".into()))?;
            let out_path = dest.join(file_name);

            // Lexical containment check on the entry path itself.
            let entry_path = std::path::Path::new(&name);
            validate_archive_member_path(entry_path).map_err(LspError::DownloadFailed)?;

            // Lexical containment check on the resolved output path
            // (the file does not exist yet, so we cannot canonicalize).
            if !out_path.starts_with(&dest) {
                return Err(LspError::DownloadFailed("path traversal blocked".into()));
            }
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)?;
            }

            let mut out = std::fs::File::create(&out_path)?;
            std::io::copy(&mut file, &mut out)?;
            return Ok(out_path);
        }
    }

    Err(LspError::DownloadFailed(format!(
        "binary '{}' not found in zip archive",
        binary_name
    )))
}

fn extract_tar_gz(
    data: &[u8],
    dest: &Path,
    binary_name: &str,
) -> Result<std::path::PathBuf, LspError> {
    use flate2::read::GzDecoder;
    use std::io::Cursor;
    use tar::Archive;

    let dest = dest
        .canonicalize()
        .map_err(|_| LspError::DownloadFailed("invalid destination".into()))?;

    let decoder = GzDecoder::new(Cursor::new(data));
    let mut archive = Archive::new(decoder);

    for entry_result in archive.entries()? {
        let mut entry = entry_result?;
        let header = entry.header().clone();
        if header.entry_type().is_symlink() || header.entry_type().is_hard_link() {
            return Err(LspError::DownloadFailed(format!(
                "symlinks and hard links are not allowed in tar.gz archive: {:?}",
                entry.path().ok().map(|p| p.to_path_buf())
            )));
        }
        let path = entry.path()?.to_path_buf();
        validate_archive_member_path(&path).map_err(LspError::DownloadFailed)?;

        let full_path = dest.join(&path);
        if !full_path.starts_with(&dest) {
            return Err(LspError::DownloadFailed("path traversal blocked".into()));
        }

        if let Some(name) = path.file_name() {
            if name.to_string_lossy() == binary_name {
                std::fs::create_dir_all(full_path.parent().unwrap_or(&dest))?;
                entry.unpack(&full_path)?;
                return Ok(full_path);
            }
        }
    }

    Err(LspError::DownloadFailed(format!(
        "binary '{}' not found in tar.gz archive",
        binary_name
    )))
}

fn extract_tar_xz(
    data: &[u8],
    dest: &Path,
    binary_name: &str,
) -> Result<std::path::PathBuf, LspError> {
    use std::io::Cursor;
    let xz_data = xz2::read::XzDecoder::new(Cursor::new(data));
    let mut archive = tar::Archive::new(xz_data);

    let dest = dest
        .canonicalize()
        .map_err(|_| LspError::DownloadFailed("invalid destination".into()))?;

    for entry in archive.entries()? {
        let mut entry = entry?;
        let header = entry.header().clone();
        if header.entry_type().is_symlink() || header.entry_type().is_hard_link() {
            return Err(LspError::DownloadFailed(format!(
                "symlinks and hard links are not allowed in tar.xz archive: {:?}",
                entry.path().ok().map(|p| p.to_path_buf())
            )));
        }
        let path = entry.path()?.to_path_buf();
        validate_archive_member_path(&path).map_err(LspError::DownloadFailed)?;

        let full_path = dest.join(&path);
        if !full_path.starts_with(&dest) {
            return Err(LspError::DownloadFailed("path traversal blocked".into()));
        }

        if let Some(parent) = full_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        entry.unpack(&full_path)?;
    }

    let bin_path = dest.join(binary_name);
    if bin_path.exists() {
        return Ok(bin_path);
    }
    for entry in walkdir::WalkDir::new(dest).into_iter().flatten() {
        let p = entry.path();
        if p.is_file() && p.file_name().is_some_and(|n| n == binary_name) {
            return Ok(p.to_path_buf());
        }
    }
    Err(LspError::DownloadFailed(format!(
        "binary '{}' not found in tar.xz archive",
        binary_name
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[tokio::test]
    async fn path_lookup_memoizes_hits_and_misses() {
        let tmp = tempfile::tempdir().unwrap();
        let path_var = tmp.path().to_string_lossy().into_owned();

        let missing = format!("m005-missing-{}", std::process::id());
        assert!(find_in_path_for_path(&missing, Some(path_var.clone()))
            .await
            .is_none());
        let missing_path = tmp.path().join(&missing);
        std::fs::write(&missing_path, "binary").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&missing_path, std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }
        assert!(
            find_in_path_for_path(&missing, Some(path_var.clone()))
                .await
                .is_none(),
            "a memoized PATH miss must not scan the directory again"
        );

        let present = format!("m005-present-{}", std::process::id());
        let present_path = tmp.path().join(&present);
        std::fs::write(&present_path, "binary").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&present_path, std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }
        assert_eq!(
            find_in_path_for_path(&present, Some(path_var.clone())).await,
            Some(present_path.clone())
        );
        std::fs::remove_file(&present_path).unwrap();
        assert_eq!(
            find_in_path_for_path(&present, Some(path_var)).await,
            Some(present_path),
            "a memoized PATH hit must not scan the directory again"
        );
    }

    #[tokio::test]
    #[ignore = "local M005 measurement; requires installed LSP binaries"]
    async fn m005_measure_binary_resolution_cost() {
        let servers = ["rust-analyzer", "pyright", "clangd"]
            .into_iter()
            .map(|id| crate::server::find_server(id).expect("server definition exists"))
            .collect::<Vec<_>>();

        let cold_started = std::time::Instant::now();
        let mut resolved = Vec::new();
        for server in &servers {
            resolved.push(
                ensure_server_binary(server)
                    .await
                    .expect("installed server resolves without download"),
            );
        }
        let cold_elapsed = cold_started.elapsed();

        let iterations = 100;
        let steady_started = std::time::Instant::now();
        for _ in 0..iterations {
            for (server, expected) in servers.iter().zip(&resolved) {
                let actual = ensure_server_binary(server)
                    .await
                    .expect("installed server continues to resolve");
                assert_eq!(&actual, expected, "server selection must remain stable");
                std::hint::black_box(actual);
            }
        }
        let steady_elapsed = steady_started.elapsed();
        let steady_calls = iterations * servers.len();
        eprintln!(
            "[m005 binary resolution] cold_set={} commands={:?} elapsed={:?}; steady_calls={} elapsed={:?} per_call={:?}",
            servers.len(),
            servers.iter().map(|server| server.command).collect::<Vec<_>>(),
            cold_elapsed,
            steady_calls,
            steady_elapsed,
            steady_elapsed / steady_calls as u32
        );
    }

    #[tokio::test]
    async fn download_follows_redirect_and_preserves_raw_bytes() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 1024];
            let _ = stream.read(&mut request).await.unwrap();
            let redirect = format!(
                "HTTP/1.1 302 Found\r\nLocation: http://{address}/binary\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            stream.write_all(redirect.as_bytes()).await.unwrap();

            let (mut stream, _) = listener.accept().await.unwrap();
            let _ = stream.read(&mut request).await.unwrap();
            stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 15\r\nConnection: close\r\n\r\nbinary contents",
                )
                .await
                .unwrap();
        });

        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("out");
        let url = format!("http://{address}/redirect");
        let url_template: &'static str = Box::leak(url.into_boxed_str());
        let server_def = LspServerDef {
            id: "fixture",
            languages: &[],
            extensions: &[],
            repo: "fixture/fixture",
            command: "fixture",
            args: &[],
            download: None,
        };
        let spec = DownloadSpec {
            url_template,
            archive_type: ArchiveType::Raw,
            binary_name: "fixture",
        };

        let path = download_server(&server_def, &spec, &dest).await.unwrap();
        assert_eq!(std::fs::read(path).unwrap(), b"binary contents");
        server.await.unwrap();
    }

    /// Build a raw tar entry header. `name` may contain malicious
    /// components to test rejection. `entry_type` follows the tar
    /// typeflag byte (b'0' = regular file, b'2' = symlink, b'1' = hardlink).
    fn build_tar_entry(name: &str, data: &[u8], entry_type: u8) -> Vec<u8> {
        let mut header = [0u8; 512];
        let name_bytes = name.as_bytes();
        let name_len = name_bytes.len().min(100);
        header[..name_len].copy_from_slice(&name_bytes[..name_len]);

        let mode = b"0000644\0";
        header[100..108].copy_from_slice(mode);
        let uid = b"0000000\0";
        header[108..116].copy_from_slice(uid);
        let gid = b"0000000\0";
        header[116..124].copy_from_slice(gid);
        let size_str = format!("{:011o}", data.len());
        header[124..124 + size_str.len()].copy_from_slice(size_str.as_bytes());
        header[136..148].copy_from_slice(b"00000000000\0");
        header[156] = entry_type;
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");

        for item in header.iter_mut().take(156).skip(148) {
            *item = b' ';
        }
        let chksum: u32 = header.iter().map(|&b| b as u32).sum();
        let chksum_str = format!("{:06o}\0 ", chksum);
        header[148..156].copy_from_slice(chksum_str.as_bytes());

        let mut out = Vec::new();
        out.extend_from_slice(&header);
        out.extend_from_slice(data);
        let padding = (512 - (data.len() % 512)) % 512;
        out.extend(std::iter::repeat_n(0u8, padding));
        out.extend(std::iter::repeat_n(0u8, 1024));
        out
    }

    fn gzip_bytes(tar_bytes: Vec<u8>) -> Vec<u8> {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(&tar_bytes).unwrap();
        encoder.finish().unwrap()
    }

    fn xz_bytes(tar_bytes: Vec<u8>) -> Vec<u8> {
        let mut encoder = xz2::write::XzEncoder::new(Vec::new(), 6);
        encoder.write_all(&tar_bytes).unwrap();
        encoder.finish().unwrap()
    }

    #[test]
    fn validate_archive_member_path_accepts_relative() {
        assert!(validate_archive_member_path(Path::new("foo/bar.txt")).is_ok());
        assert!(validate_archive_member_path(Path::new("./foo")).is_ok());
    }

    #[test]
    fn validate_archive_member_path_rejects_parent() {
        assert!(validate_archive_member_path(Path::new("../foo")).is_err());
        assert!(validate_archive_member_path(Path::new("a/../../b")).is_err());
    }

    #[test]
    fn validate_archive_member_path_rejects_absolute() {
        assert!(validate_archive_member_path(Path::new("/etc/passwd")).is_err());
    }

    #[test]
    fn tar_gz_extracts_valid_entry() {
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("out");
        std::fs::create_dir_all(&dest).unwrap();

        let tar_bytes = build_tar_entry("mybin", b"binary contents", b'0');
        let gz = gzip_bytes(tar_bytes);

        let result = extract_tar_gz(&gz, &dest, "mybin").expect("should extract");
        assert!(result.exists());
        assert_eq!(std::fs::read(&result).unwrap(), b"binary contents");
    }

    #[test]
    fn tar_gz_rejects_parent_traversal_entry() {
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("out");
        std::fs::create_dir_all(&dest).unwrap();

        let tar_bytes = build_tar_entry("../escape", b"bad", b'0');
        let gz = gzip_bytes(tar_bytes);

        let err = extract_tar_gz(&gz, &dest, "escape").unwrap_err();
        assert!(matches!(err, LspError::DownloadFailed(_)));
    }

    #[test]
    fn tar_gz_rejects_absolute_path_entry() {
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("out");
        std::fs::create_dir_all(&dest).unwrap();

        let tar_bytes = build_tar_entry("/etc/passwd", b"bad", b'0');
        let gz = gzip_bytes(tar_bytes);

        let err = extract_tar_gz(&gz, &dest, "passwd").unwrap_err();
        assert!(matches!(err, LspError::DownloadFailed(_)));
    }

    #[test]
    fn tar_gz_rejects_symlink_entry() {
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("out");
        std::fs::create_dir_all(&dest).unwrap();

        let tar_bytes = build_tar_entry("link_to_passwd", b"/etc/passwd", b'2');
        let gz = gzip_bytes(tar_bytes);

        let err = extract_tar_gz(&gz, &dest, "link_to_passwd").unwrap_err();
        assert!(matches!(err, LspError::DownloadFailed(_)));
    }

    #[test]
    fn tar_gz_rejects_hardlink_entry() {
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("out");
        std::fs::create_dir_all(&dest).unwrap();

        let tar_bytes = build_tar_entry("hardlink", b"other", b'1');
        let gz = gzip_bytes(tar_bytes);

        let err = extract_tar_gz(&gz, &dest, "hardlink").unwrap_err();
        assert!(matches!(err, LspError::DownloadFailed(_)));
    }

    #[test]
    fn tar_xz_rejects_parent_traversal_entry() {
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("out");
        std::fs::create_dir_all(&dest).unwrap();

        let tar_bytes = build_tar_entry("../escape", b"bad", b'0');
        let xz = xz_bytes(tar_bytes);

        let err = extract_tar_xz(&xz, &dest, "escape").unwrap_err();
        assert!(matches!(err, LspError::DownloadFailed(_)));
    }

    #[test]
    fn tar_xz_rejects_symlink_entry() {
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("out");
        std::fs::create_dir_all(&dest).unwrap();

        let tar_bytes = build_tar_entry("link_to_passwd", b"/etc/passwd", b'2');
        let xz = xz_bytes(tar_bytes);

        let err = extract_tar_xz(&xz, &dest, "link_to_passwd").unwrap_err();
        assert!(matches!(err, LspError::DownloadFailed(_)));
    }

    #[test]
    fn zip_extracts_valid_entry() {
        use std::io::Cursor;
        use zip::write::SimpleFileOptions;
        use zip::ZipWriter;

        let buf: Vec<u8> = Vec::new();
        let mut writer = ZipWriter::new(Cursor::new(buf));
        let opts = SimpleFileOptions::default();
        writer.start_file("mybin", opts).unwrap();
        use std::io::Write as _;
        writer.write_all(b"binary contents").unwrap();
        let inner = writer.finish().unwrap();
        let zip_bytes = inner.into_inner();

        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("out");
        std::fs::create_dir_all(&dest).unwrap();

        let result = extract_zip(&zip_bytes, &dest, "mybin").expect("should extract");
        assert!(result.exists());
        assert_eq!(std::fs::read(&result).unwrap(), b"binary contents");
    }

    #[test]
    fn zip_rejects_symlink_entry() {
        use std::io::Cursor;
        use zip::write::SimpleFileOptions;
        use zip::ZipWriter;

        let buf: Vec<u8> = Vec::new();
        let mut writer = ZipWriter::new(Cursor::new(buf));
        let opts = SimpleFileOptions::default();
        writer.add_symlink("linkname", "/etc/passwd", opts).unwrap();
        let inner = writer.finish().unwrap();
        let zip_bytes = inner.into_inner();

        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("out");
        std::fs::create_dir_all(&dest).unwrap();

        let err = extract_zip(&zip_bytes, &dest, "linkname").unwrap_err();
        assert!(matches!(err, LspError::DownloadFailed(_)));
    }

    #[test]
    fn zip_rejects_traversal_entry_name() {
        use std::io::Cursor;
        use zip::write::SimpleFileOptions;
        use zip::ZipWriter;

        let buf: Vec<u8> = Vec::new();
        let mut writer = ZipWriter::new(Cursor::new(buf));
        let opts = SimpleFileOptions::default();
        writer.start_file("good/../mybin", opts).unwrap();
        use std::io::Write as _;
        writer.write_all(b"binary contents").unwrap();
        let inner = writer.finish().unwrap();
        let zip_bytes = inner.into_inner();

        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("out");
        std::fs::create_dir_all(&dest).unwrap();

        let err = extract_zip(&zip_bytes, &dest, "mybin").unwrap_err();
        assert!(matches!(err, LspError::DownloadFailed(_)));
    }
}
