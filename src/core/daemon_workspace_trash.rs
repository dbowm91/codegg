//! Platform trash adapter for daemon-owned workspace file mutations (ADR-0101).
//!
//! Moves entries to the user's system trash with collision-free names and
//! records the restore identity in memory. The adapter is injectable for
//! tests and explicit refusal (never permanent delete) on unsupported hosts.

use std::io::Write;
use std::path::{Path, PathBuf};

use codegg_protocol::workspace_files::{
    WorkspaceFileMutationOutcomeDto, MAX_WORKSPACE_FILE_COMPONENT_BYTES,
};

const MAX_TRASH_NAME_ATTEMPTS: usize = 10_000;

/// Trash directory layout used by one adapter instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrashLayout {
    /// macOS flat `.Trash` directory.
    MacFlat,
    /// freedesktop `files/` + `info/` layout.
    Freedesktop,
}

#[derive(Debug)]
enum TrashMode {
    Platform,
    Custom { root: PathBuf, layout: TrashLayout },
    Unsupported,
}

/// Restore identity for one trashed entry; internal to the daemon journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TrashIdentity {
    pub(crate) trashed_path: PathBuf,
    pub(crate) info_path: Option<PathBuf>,
    pub(crate) original_path: PathBuf,
}

/// Typed trash refusal with a bounded static message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TrashFailure {
    pub(crate) outcome: WorkspaceFileMutationOutcomeDto,
    pub(crate) message: &'static str,
}

impl TrashFailure {
    fn refused(message: &'static str) -> Self {
        Self {
            outcome: WorkspaceFileMutationOutcomeDto::Refused,
            message,
        }
    }

    fn unsupported(message: &'static str) -> Self {
        Self {
            outcome: WorkspaceFileMutationOutcomeDto::Unsupported,
            message,
        }
    }
}

/// Daemon-owned system trash adapter with a test-injectable mode.
#[derive(Debug)]
pub(crate) struct WorkspaceTrashAdapter {
    mode: parking_lot::Mutex<TrashMode>,
}

impl WorkspaceTrashAdapter {
    pub(crate) fn platform() -> Self {
        Self {
            mode: parking_lot::Mutex::new(TrashMode::Platform),
        }
    }

    pub(crate) fn set_platform(&self) {
        *self.mode.lock() = TrashMode::Platform;
    }

    pub(crate) fn set_custom(&self, root: PathBuf, layout: TrashLayout) {
        *self.mode.lock() = TrashMode::Custom { root, layout };
    }

    pub(crate) fn set_unsupported_for_tests(&self) {
        *self.mode.lock() = TrashMode::Unsupported;
    }

    /// Move one workspace entry to the configured system trash.
    pub(crate) fn trash(&self, source: &Path) -> Result<TrashIdentity, TrashFailure> {
        let name = source
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .ok_or_else(|| TrashFailure::refused("entry name is unavailable"))?
            .to_owned();
        let (layout, custom_root) = {
            let mode = self.mode.lock();
            match &*mode {
                TrashMode::Platform => (
                    platform_layout().ok_or_else(|| {
                        TrashFailure::unsupported("system trash is unavailable on this platform")
                    })?,
                    None,
                ),
                TrashMode::Custom { root, layout } => (*layout, Some(root.clone())),
                TrashMode::Unsupported => {
                    return Err(TrashFailure::unsupported(
                        "system trash is unavailable on this platform",
                    ))
                }
            }
        };
        match layout {
            TrashLayout::MacFlat => trash_mac_flat(source, &name, custom_root),
            TrashLayout::Freedesktop => trash_freedesktop(source, &name, custom_root),
        }
    }

    /// Restore a trashed entry only when its original path is free.
    pub(crate) fn restore(&self, identity: &TrashIdentity) -> Result<(), TrashFailure> {
        let original = &identity.original_path;
        let trashed = &identity.trashed_path;
        match std::fs::symlink_metadata(trashed) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(TrashFailure::refused(
                    "cannot undo: the trashed entry is no longer in the trash",
                ))
            }
            Err(_) => {
                return Err(TrashFailure::refused(
                    "cannot undo: the trash entry is unavailable",
                ))
            }
        }
        let Some(parent) = original.parent() else {
            return Err(TrashFailure::refused(
                "cannot undo: the original directory is unavailable",
            ));
        };
        match std::fs::symlink_metadata(parent) {
            Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
            _ => {
                return Err(TrashFailure::refused(
                    "cannot undo: the original directory is unavailable",
                ))
            }
        }
        match std::fs::symlink_metadata(original) {
            Ok(_) => {
                return Err(TrashFailure::refused(
                    "cannot undo: the original path already exists",
                ))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {
                return Err(TrashFailure::refused(
                    "cannot undo: the original path is unavailable",
                ))
            }
        }
        std::fs::rename(trashed, original).map_err(|_| {
            TrashFailure::refused("cannot undo: could not restore the trashed entry")
        })?;
        if let Some(info) = &identity.info_path {
            let _ = std::fs::remove_file(info);
        }
        sync_dir(parent);
        Ok(())
    }
}

/// Layout for the test-injected trash root on the host platform.
pub(crate) fn default_custom_layout() -> TrashLayout {
    if cfg!(target_os = "linux") {
        TrashLayout::Freedesktop
    } else {
        TrashLayout::MacFlat
    }
}

fn platform_layout() -> Option<TrashLayout> {
    if cfg!(target_os = "macos") {
        Some(TrashLayout::MacFlat)
    } else if cfg!(target_os = "linux") {
        Some(TrashLayout::Freedesktop)
    } else {
        None
    }
}

fn trash_candidate(base: &str, attempt: usize) -> String {
    if attempt == 0 {
        base.to_owned()
    } else {
        format!("{base} ({attempt})")
    }
}

fn path_exists(path: &Path) -> Result<bool, TrashFailure> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(TrashFailure::refused("could not inspect the system trash")),
    }
}

fn is_cross_device(error: &std::io::Error) -> bool {
    error.raw_os_error() == Some(18)
}

fn sync_dir(path: &Path) {
    if let Ok(directory) = std::fs::File::open(path) {
        let _ = directory.sync_all();
    }
}

fn trash_mac_flat(
    source: &Path,
    base: &str,
    custom_root: Option<PathBuf>,
) -> Result<TrashIdentity, TrashFailure> {
    let root = match custom_root {
        Some(root) => {
            std::fs::create_dir_all(&root)
                .map_err(|_| TrashFailure::refused("system trash is unavailable"))?;
            root
        }
        None => mac_platform_trash_root(source)?,
    };
    for attempt in 0..MAX_TRASH_NAME_ATTEMPTS {
        let name = trash_candidate(base, attempt);
        if name.len() > MAX_WORKSPACE_FILE_COMPONENT_BYTES {
            break;
        }
        let target = root.join(&name);
        if path_exists(&target)? {
            continue;
        }
        match std::fs::rename(source, &target) {
            Ok(()) => {
                sync_dir(&root);
                return Ok(TrashIdentity {
                    trashed_path: target,
                    info_path: None,
                    original_path: source.to_path_buf(),
                });
            }
            Err(error) if is_cross_device(&error) => {
                return Err(TrashFailure::refused(
                    "workspace and trash are on different filesystems",
                ))
            }
            Err(_) => {
                return Err(TrashFailure::refused(
                    "could not move the entry to the system trash",
                ))
            }
        }
    }
    Err(TrashFailure::refused(
        "could not find an available name in the system trash",
    ))
}

#[cfg(unix)]
fn mac_platform_trash_root(source: &Path) -> Result<PathBuf, TrashFailure> {
    use std::os::unix::fs::MetadataExt;
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| TrashFailure::refused("home directory is unavailable"))?;
    let parent = source
        .parent()
        .ok_or_else(|| TrashFailure::refused("entry parent is unavailable"))?;
    let source_meta = std::fs::symlink_metadata(parent)
        .map_err(|_| TrashFailure::refused("could not inspect the workspace volume"))?;
    let home_meta = std::fs::metadata(&home)
        .map_err(|_| TrashFailure::refused("could not inspect the trash volume"))?;
    if source_meta.dev() == home_meta.dev() {
        let root = home.join(".Trash");
        std::fs::create_dir_all(&root)
            .map_err(|_| TrashFailure::refused("could not open the system trash"))?;
        return Ok(root);
    }
    let mut mount = parent.to_path_buf();
    while let Some(ancestor) = mount.parent() {
        match std::fs::metadata(ancestor) {
            Ok(meta) if meta.dev() == source_meta.dev() => mount = ancestor.to_path_buf(),
            _ => break,
        }
    }
    let root = mount.join(".Trashes").join(home_meta.uid().to_string());
    match std::fs::symlink_metadata(&root) {
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => Ok(root),
        _ => Err(TrashFailure::refused(
            "the workspace volume has no usable system trash",
        )),
    }
}

#[cfg(not(unix))]
fn mac_platform_trash_root(_source: &Path) -> Result<PathBuf, TrashFailure> {
    Err(TrashFailure::refused(
        "system trash is unavailable on this platform",
    ))
}

fn freedesktop_dirs(
    custom_root: Option<PathBuf>,
) -> Result<(PathBuf, PathBuf, PathBuf), TrashFailure> {
    let root = match custom_root {
        Some(root) => root,
        None => {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .ok_or_else(|| TrashFailure::refused("home directory is unavailable"))?;
            std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .map(|path| path.join("Trash"))
                .unwrap_or_else(|| home.join(".local").join("share").join("Trash"))
        }
    };
    let files = root.join("files");
    let info = root.join("info");
    std::fs::create_dir_all(&files)
        .map_err(|_| TrashFailure::refused("system trash is unavailable"))?;
    std::fs::create_dir_all(&info)
        .map_err(|_| TrashFailure::refused("system trash is unavailable"))?;
    Ok((root, files, info))
}

fn trash_freedesktop(
    source: &Path,
    base: &str,
    custom_root: Option<PathBuf>,
) -> Result<TrashIdentity, TrashFailure> {
    let (root, files, info) = freedesktop_dirs(custom_root)?;
    let original = source.to_path_buf();
    let contents = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        percent_encode_path(&original),
        chrono::Local::now().format("%Y-%m-%dT%H:%M:%S")
    );
    for attempt in 0..MAX_TRASH_NAME_ATTEMPTS {
        let name = trash_candidate(base, attempt);
        if name.len() > MAX_WORKSPACE_FILE_COMPONENT_BYTES {
            break;
        }
        let target = files.join(&name);
        let info_path = info.join(format!("{name}.trashinfo"));
        if path_exists(&target)? || path_exists(&info_path)? {
            continue;
        }
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&info_path)
        {
            Ok(mut file) => {
                if file
                    .write_all(contents.as_bytes())
                    .and_then(|_| file.sync_all())
                    .is_err()
                {
                    let _ = std::fs::remove_file(&info_path);
                    return Err(TrashFailure::refused("could not record the trash entry"));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err(TrashFailure::refused("could not record the trash entry")),
        }
        match std::fs::rename(source, &target) {
            Ok(()) => {
                sync_dir(&files);
                sync_dir(&info);
                sync_dir(&root);
                return Ok(TrashIdentity {
                    trashed_path: target,
                    info_path: Some(info_path),
                    original_path: original,
                });
            }
            Err(error) => {
                let _ = std::fs::remove_file(&info_path);
                if is_cross_device(&error) {
                    return Err(TrashFailure::refused(
                        "workspace and trash are on different filesystems",
                    ));
                }
                return Err(TrashFailure::refused(
                    "could not move the entry to the system trash",
                ));
            }
        }
    }
    Err(TrashFailure::refused(
        "could not find an available name in the system trash",
    ))
}

#[cfg(unix)]
fn percent_encode_path(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut encoded = String::new();
    for &byte in path.as_os_str().as_bytes() {
        let keep = byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.' | b'~');
        if keep {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

#[cfg(not(unix))]
fn percent_encode_path(path: &Path) -> String {
    let mut encoded = String::new();
    for byte in path.to_string_lossy().bytes() {
        let keep = byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.' | b'~');
        if keep {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    fn custom_adapter(root: &Path, layout: TrashLayout) -> WorkspaceTrashAdapter {
        let adapter = WorkspaceTrashAdapter::platform();
        adapter.set_custom(root.to_path_buf(), layout);
        adapter
    }

    #[test]
    fn mac_flat_trash_uses_collision_free_names_and_restores() {
        let fixture = tempfile::tempdir().expect("fixture");
        let workspace = fixture.path().join("workspace");
        let trash_root = fixture.path().join("trash");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let adapter = custom_adapter(&trash_root, TrashLayout::MacFlat);
        std::fs::write(workspace.join("notes.txt"), "first").expect("first");
        let first = adapter
            .trash(&workspace.join("notes.txt"))
            .expect("trash first");
        assert_eq!(first.trashed_path, trash_root.join("notes.txt"));
        assert!(first.info_path.is_none());
        assert!(!workspace.join("notes.txt").exists());
        std::fs::write(workspace.join("notes.txt"), "second").expect("second");
        let second = adapter
            .trash(&workspace.join("notes.txt"))
            .expect("trash second");
        assert_eq!(second.trashed_path, trash_root.join("notes.txt (1)"));
        assert_eq!(
            std::fs::read_to_string(&second.trashed_path).expect("second content"),
            "second"
        );
        adapter.restore(&second).expect("restore second");
        assert_eq!(
            std::fs::read_to_string(workspace.join("notes.txt")).expect("restored content"),
            "second"
        );
        assert!(!second.trashed_path.exists());
        std::fs::remove_file(workspace.join("notes.txt")).expect("clear restored path");
        adapter.restore(&first).expect("restore first");
        assert_eq!(
            std::fs::read_to_string(workspace.join("notes.txt")).expect("restored first"),
            "first"
        );
    }

    #[test]
    fn restore_refuses_missing_trash_entry_and_occupied_original() {
        let fixture = tempfile::tempdir().expect("fixture");
        let workspace = fixture.path().join("workspace");
        let trash_root = fixture.path().join("trash");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let adapter = custom_adapter(&trash_root, TrashLayout::MacFlat);
        std::fs::write(workspace.join("a.txt"), "a").expect("seed");
        let identity = adapter.trash(&workspace.join("a.txt")).expect("trash");
        std::fs::write(workspace.join("a.txt"), "conflict").expect("conflict");
        let occupied = adapter.restore(&identity).expect_err("occupied original");
        assert_eq!(occupied.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        assert_eq!(
            occupied.message,
            "cannot undo: the original path already exists"
        );
        assert!(identity.trashed_path.is_file());
        std::fs::remove_file(workspace.join("a.txt")).expect("clear conflict");
        std::fs::remove_file(&identity.trashed_path).expect("external removal");
        let missing = adapter.restore(&identity).expect_err("missing trash entry");
        assert_eq!(
            missing.message,
            "cannot undo: the trashed entry is no longer in the trash"
        );
        assert!(!workspace.join("a.txt").exists());
    }

    #[test]
    fn freedesktop_trash_writes_trashinfo_and_restore_removes_it() {
        let fixture = tempfile::tempdir().expect("fixture");
        let workspace = fixture.path().join("work space");
        let trash_root = fixture.path().join("trash");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let adapter = custom_adapter(&trash_root, TrashLayout::Freedesktop);
        let source = workspace.join("file name.txt");
        std::fs::write(&source, "payload").expect("seed");
        let identity = adapter.trash(&source).expect("trash");
        assert_eq!(
            identity.trashed_path,
            trash_root.join("files").join("file name.txt")
        );
        let info_path = identity.info_path.clone().expect("trashinfo");
        assert_eq!(
            info_path,
            trash_root.join("info").join("file name.txt.trashinfo")
        );
        let info = std::fs::read_to_string(&info_path).expect("trashinfo content");
        assert!(info.starts_with("[Trash Info]\n"));
        assert!(
            info.contains(&format!("Path={}", percent_encode_path(&source))),
            "trashinfo must record the encoded path: {info}"
        );
        assert!(
            info.contains("%20"),
            "spaces must be percent-encoded: {info}"
        );
        assert!(
            info.contains("DeletionDate="),
            "missing deletion date: {info}"
        );
        std::fs::write(&source, "again").expect("seed again");
        let second = adapter.trash(&source).expect("trash second");
        assert_eq!(
            second.trashed_path,
            trash_root.join("files").join("file name.txt (1)")
        );
        adapter.restore(&second).expect("restore second");
        assert!(
            !second.info_path.as_ref().expect("info path").exists(),
            "restore must remove the trashinfo sidecar"
        );
        assert!(source.is_file());
    }

    #[test]
    fn unsupported_adapter_refuses_and_leaves_source() {
        let fixture = tempfile::tempdir().expect("fixture");
        let workspace = fixture.path().join("workspace");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let source = workspace.join("keep.txt");
        std::fs::write(&source, "keep").expect("seed");
        let adapter = WorkspaceTrashAdapter::platform();
        adapter.set_unsupported_for_tests();
        let refusal = adapter.trash(&source).expect_err("unsupported");
        assert_eq!(
            refusal.outcome,
            WorkspaceFileMutationOutcomeDto::Unsupported
        );
        assert_eq!(
            refusal.message,
            "system trash is unavailable on this platform"
        );
        assert_eq!(std::fs::read_to_string(&source).expect("source"), "keep");
    }
}
