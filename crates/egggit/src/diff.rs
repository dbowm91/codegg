use crate::consistency::{GitReadConsistency, GitReadFact};
use crate::EgggitError;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ChangedFile {
    pub path: String,
    pub kind: ChangeKind,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    #[default]
    Other,
}

impl ChangeKind {
    /// Stable wire/model string. Do not derive payloads from `Debug`
    /// formatting so variant renames cannot silently change output.
    pub fn as_str(self) -> &'static str {
        match self {
            ChangeKind::Added => "added",
            ChangeKind::Modified => "modified",
            ChangeKind::Deleted => "deleted",
            ChangeKind::Renamed => "renamed",
            ChangeKind::Copied => "copied",
            ChangeKind::Other => "other",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct DiffSummary {
    pub files_changed: usize,
    pub insertions: usize,
    pub deletions: usize,
    pub files: Vec<ChangedFile>,
}

/// One inclusive 1-based changed line range in the current on-disk file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct LineRange {
    pub start: u32,
    pub end: u32,
}

/// Bounded changed-line ranges for one tracked file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChangedFileLines {
    pub path: String,
    pub ranges: Vec<LineRange>,
    pub total_ranges: usize,
    pub truncated: bool,
}

/// Bounded changed-line projection of the working tree against `HEAD`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChangedLinesSummary {
    pub files: Vec<ChangedFileLines>,
    pub total_files: usize,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FileDiff {
    pub path: String,
    pub patch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PatchValidation {
    pub valid: bool,
    pub error: Option<String>,
}

fn decode_rename_path(path: &str) -> Option<String> {
    let start = path.find('{')?;
    let end = start + path[start..].find('}')?;
    let (old, new) = path[start + 1..end].split_once(" => ")?;
    if old.is_empty() || new.is_empty() {
        return None;
    }
    Some(format!("{}{}{}", &path[..start], new, &path[end + 1..]))
}

fn parse_numstat_line(line: &str) -> Option<ChangedFile> {
    let mut parts = line.splitn(3, '\t');
    let added = parts.next()?;
    let removed = parts.next()?;
    let raw_path = parts.next()?;
    let renamed_path = decode_rename_path(raw_path);
    let path = renamed_path
        .as_ref()
        .cloned()
        .unwrap_or_else(|| raw_path.to_string());
    let kind = if renamed_path.is_some() {
        ChangeKind::Renamed
    } else if added.starts_with('-') && removed.starts_with('-') {
        ChangeKind::Deleted
    } else if added == "0" && removed == "0" {
        ChangeKind::Added
    } else {
        ChangeKind::Modified
    };
    Some(ChangedFile { path, kind })
}

async fn capture_diff(
    root: &Path,
    base: Option<&str>,
    args: &[&str],
) -> Result<GitReadFact<String>, EgggitError> {
    let mut full: Vec<String> = Vec::with_capacity(args.len() + 2);
    // args typically start with "diff". Insert base right after the subcommand.
    let mut inserted_base = false;
    for (i, a) in args.iter().enumerate() {
        full.push(a.to_string());
        if i == 0 && *a == "diff" {
            let b = base.unwrap_or("HEAD");
            full.push(b.to_string());
            inserted_base = true;
        }
    }
    if !inserted_base {
        if let Some(b) = base {
            full.push(b.to_string());
        }
    }
    let output = crate::process::run(&full, root).await?;
    if !output.status.success() {
        return Err(EgggitError::Git(
            String::from_utf8_lossy(&output.stderr).to_string(),
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    Ok(GitReadFact::new(stdout, output.consistency))
}

/// Fold the classes of a multi-spawn read into the composite class.
///
/// The composite is the **weakest** class among the contributing reads: a
/// read assembled from several spawns is only as strong as its weakest
/// part. A contributing read that produced no result at all observed no
/// object generation, so it contributes
/// [`GitReadConsistency::NoObjectGeneration`].
fn composite_class(contributions: &[Option<GitReadConsistency>]) -> GitReadConsistency {
    let mut composite: Option<GitReadConsistency> = None;
    for contribution in contributions {
        let class = contribution.unwrap_or(GitReadConsistency::NoObjectGeneration);
        composite = Some(match composite {
            Some(accumulated) => accumulated.weaker(class),
            None => class,
        });
    }
    composite.unwrap_or(GitReadConsistency::NoObjectGeneration)
}

/// Summarize the diff between `base` (or `HEAD`) and the working tree.
///
/// The summary is assembled from two Git spawns (`--numstat` and
/// `--shortstat`), so the carried class is the weaker of the two.
pub async fn diff_summary(
    root: &Path,
    base: Option<&str>,
) -> Result<GitReadFact<DiffSummary>, EgggitError> {
    let out = capture_diff(root, base, &["diff", "--numstat"]).await?;
    let numstat_class = out.class();
    let out = out.into_value();
    let mut summary = DiffSummary::default();
    for line in out.lines() {
        if let Some(file) = parse_numstat_line(line) {
            summary.files.push(file);
        }
    }
    let stat = capture_diff(root, base, &["diff", "--shortstat"]).await?;
    let shortstat_class = stat.class();
    let stat = stat.into_value();
    let trimmed = stat.trim().to_string();
    if !trimmed.is_empty() {
        let mut tokens = trimmed.split_whitespace();
        if let Some(s) = tokens.next() {
            summary.files_changed = s.parse().unwrap_or(0);
        }
        summary.insertions = count_after(&trimmed, "insertion");
        summary.deletions = count_after(&trimmed, "deletion");
    }
    if summary.files_changed == 0 {
        summary.files_changed = summary.files.len();
    }
    let composite = composite_class(&[Some(numstat_class), Some(shortstat_class)]);
    Ok(GitReadFact::new(summary, composite))
}

/// What slice of the working tree a diff should cover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffMode {
    /// All changes between the working tree and `HEAD` (staged +
    /// unstaged combined).
    Head,
    /// Staged changes against `HEAD` (`git diff --cached HEAD`).
    Staged,
    /// Diff against an explicit base ref. Equivalent to
    /// `git diff <base>`.
    Base(&'static str),
}

impl DiffMode {
    /// Render the mode as the trailing argument list passed to
    /// `git diff`. The "diff" subcommand is assumed to already be
    /// present at the start of `args`.
    fn extra_args(self) -> Vec<&'static str> {
        match self {
            DiffMode::Head => Vec::new(),
            DiffMode::Staged => vec!["--cached", "HEAD"],
            DiffMode::Base(_) => Vec::new(),
        }
    }
}

/// Capture the full unified diff text for the requested mode.
///
/// The `mode` argument selects whether the diff covers all changes
/// against `HEAD` (default), staged changes only, or an explicit
/// base ref. The returned text is the raw output of `git diff` for
/// the requested slice.
///
/// The result carries the consistency class of the single contributing
/// Git spawn.
pub async fn diff_text(root: &Path, mode: DiffMode) -> Result<GitReadFact<String>, EgggitError> {
    let extras = mode.extra_args();
    let base = match mode {
        DiffMode::Base(b) => Some(b),
        _ => None,
    };

    // Build the full arg list. For Staged, `extras` already contains
    // `--cached HEAD`, so we don't append the base a second time.
    let mut full: Vec<String> = Vec::with_capacity(extras.len() + 2);
    full.push("diff".to_string());
    for a in &extras {
        full.push((*a).to_string());
    }
    if let Some(b) = base {
        full.push(b.to_string());
    }

    let refs: Vec<&str> = full.iter().map(|s| s.as_str()).collect();
    run_diff(root, &refs).await
}

/// Derive bounded changed line ranges for tracked files against `HEAD`.
///
/// One unified diff spawn is parsed section by section. Added lines are
/// recorded at their new-file line numbers; deletion-only hunks add no
/// range, non-deleted files stay in the summary, and deleted or binary files
/// carry none. Ranges merge when adjacent and are capped per file and overall.
/// Repository-root discovery stays outside this helper: the trusted runner
/// pins the worktree to the supplied root, so callers pass the repository root
/// itself (resolved from the daemon's durable workspace binding).
pub async fn changed_line_ranges(
    root: &Path,
    max_files: usize,
    max_ranges_per_file: usize,
    max_ranges_total: usize,
) -> Result<GitReadFact<ChangedLinesSummary>, EgggitError> {
    let out = capture_diff(root, None, &["diff", "--no-color", "--unified=0"]).await?;
    let consistency = out.class();
    let summary = parse_changed_lines(
        &out.into_value(),
        max_files,
        max_ranges_per_file,
        max_ranges_total,
    );
    Ok(GitReadFact::new(summary, consistency))
}

fn parse_changed_lines(
    diff: &str,
    max_files: usize,
    max_ranges_per_file: usize,
    max_ranges_total: usize,
) -> ChangedLinesSummary {
    #[derive(Default)]
    struct Section {
        path: Option<String>,
        deleted: bool,
        ranges: Vec<LineRange>,
        hunk_new_line: u32,
        hunk_added: bool,
        hunk_removed: bool,
        in_hunk: bool,
    }
    impl Section {
        fn finish_hunk(&mut self) {
            self.in_hunk = false;
            self.hunk_added = false;
            self.hunk_removed = false;
        }
    }
    fn merge_ranges(mut ranges: Vec<LineRange>) -> Vec<LineRange> {
        ranges.sort_by_key(|range| (range.start, range.end));
        let mut merged: Vec<LineRange> = Vec::with_capacity(ranges.len());
        for range in ranges {
            let start = range.start.max(1);
            let end = range.end.max(start);
            if let Some(last) = merged.last_mut() {
                if start <= last.end.saturating_add(1) {
                    last.end = last.end.max(end);
                    continue;
                }
            }
            merged.push(LineRange { start, end });
        }
        merged
    }

    let mut summary = ChangedLinesSummary::default();
    let mut current: Option<Section> = None;
    let mut total_ranges_used = 0usize;

    let finalize =
        |section: Section, summary: &mut ChangedLinesSummary, total_ranges_used: &mut usize| {
            let Section {
                path: Some(path),
                deleted: false,
                ranges,
                ..
            } = section
            else {
                return;
            };
            summary.total_files += 1;
            let merged = merge_ranges(ranges);
            let total_ranges = merged.len();
            let mut truncated = total_ranges > max_ranges_per_file;
            let per_file: Vec<LineRange> = merged.into_iter().take(max_ranges_per_file).collect();
            let remaining_total = max_ranges_total.saturating_sub(*total_ranges_used);
            let kept: Vec<LineRange> = if per_file.len() > remaining_total {
                truncated = true;
                per_file.into_iter().take(remaining_total).collect()
            } else {
                per_file
            };
            *total_ranges_used = total_ranges_used.saturating_add(kept.len());
            if summary.files.len() >= max_files {
                summary.truncated = true;
                return;
            }
            summary.files.push(ChangedFileLines {
                path,
                ranges: kept,
                total_ranges,
                truncated,
            });
        };

    for line in diff.split('\n') {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            if let Some(mut section) = current.take() {
                section.finish_hunk();
                finalize(section, &mut summary, &mut total_ranges_used);
            }
            let _ = rest;
            current = Some(Section::default());
            continue;
        }
        let Some(section) = current.as_mut() else {
            continue;
        };
        if let Some(rest) = line.strip_prefix("+++ ") {
            let path_part = rest.split('\t').next().unwrap_or(rest).trim();
            if path_part == "/dev/null" {
                section.deleted = true;
            } else {
                section.path = strip_diff_path(path_part);
            }
            continue;
        }
        if line.starts_with("--- ") {
            continue;
        }
        if line.starts_with("@@ ") {
            section.finish_hunk();
            if let Some((_os, _oc, ns, _nc)) = parse_hunk_header(line) {
                section.hunk_new_line = ns;
            }
            section.in_hunk = true;
            continue;
        }
        if !section.in_hunk {
            continue;
        }
        if line.starts_with('+') {
            if !line.starts_with("+++") {
                let number = section.hunk_new_line.max(1);
                section.ranges.push(LineRange {
                    start: number,
                    end: number,
                });
                section.hunk_new_line = section.hunk_new_line.saturating_add(1).max(1);
                section.hunk_added = true;
            }
        } else if line.starts_with('-') {
            if !line.starts_with("---") {
                section.hunk_removed = true;
            }
        } else if line.starts_with(' ') {
            section.hunk_new_line = section.hunk_new_line.saturating_add(1).max(1);
        }
    }
    if let Some(mut section) = current.take() {
        section.finish_hunk();
        finalize(section, &mut summary, &mut total_ranges_used);
    }
    summary
}

fn parse_hunk_header(line: &str) -> Option<(u32, u32, u32, u32)> {
    let rest = line.strip_prefix("@@ ")?;
    let end = rest.find(" @@")?;
    let spec = &rest[..end];
    let mut parts = spec.split_whitespace();
    let old = parts.next()?.strip_prefix('-')?;
    let new = parts.next()?.strip_prefix('+')?;
    let (old_start, old_count) = parse_hunk_span(old)?;
    let (new_start, new_count) = parse_hunk_span(new)?;
    Some((old_start, old_count, new_start, new_count))
}

fn parse_hunk_span(span: &str) -> Option<(u32, u32)> {
    match span.split_once(',') {
        Some((start, count)) => Some((start.parse().ok()?, count.parse().ok()?)),
        None => Some((span.parse().ok()?, 1)),
    }
}

fn strip_diff_path(raw: &str) -> Option<String> {
    let raw = raw.split('\t').next().unwrap_or(raw);
    let unquoted = if raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2 {
        unquote_git_path(&raw[1..raw.len() - 1])?
    } else {
        raw.to_string()
    };
    let path = unquoted
        .strip_prefix("b/")
        .or_else(|| unquoted.strip_prefix("a/"))
        .unwrap_or(&unquoted);
    if path.is_empty() {
        None
    } else {
        Some(path.to_string())
    }
}

fn unquote_git_path(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte != b'\\' {
            out.push(byte);
            index += 1;
            continue;
        }
        index += 1;
        let escaped = *bytes.get(index)?;
        index += 1;
        match escaped {
            b'\\' => out.push(b'\\'),
            b'"' => out.push(b'"'),
            b'n' => out.push(b'\n'),
            b't' => out.push(b'\t'),
            b'r' => out.push(b'\r'),
            b'0'..=b'7' => {
                let mut value = (escaped - b'0') as u32;
                for _ in 0..2 {
                    let next = *bytes.get(index)?;
                    if !(b'0'..=b'7').contains(&next) {
                        return None;
                    }
                    value = value * 8 + (next - b'0') as u32;
                    index += 1;
                }
                out.push(u8::try_from(value).ok()?);
            }
            other => out.push(other),
        }
    }
    String::from_utf8(out).ok()
}

async fn run_diff(root: &Path, args: &[&str]) -> Result<GitReadFact<String>, EgggitError> {
    if !root.exists() {
        return Err(EgggitError::NotARepository(root.display().to_string()));
    }
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let output = crate::process::run(&args, root).await?;
    if !output.status.success() {
        return Err(EgggitError::Git(
            String::from_utf8_lossy(&output.stderr).to_string(),
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    Ok(GitReadFact::new(stdout, output.consistency))
}

fn count_after(haystack: &str, needle: &str) -> usize {
    if let Some(idx) = haystack.find(needle) {
        let before = &haystack[..idx];
        if let Some(last) = before.split_whitespace().last() {
            return last.parse().unwrap_or(0);
        }
    }
    0
}

/// List the files changed against `base` (or `HEAD`).
///
/// The class is the composite class of the underlying
/// [`diff_summary`] read.
pub async fn changed_files(
    root: &Path,
    base: Option<&str>,
) -> Result<GitReadFact<Vec<ChangedFile>>, EgggitError> {
    let summary = diff_summary(root, base).await?;
    Ok(summary.map(|summary| summary.files))
}

/// Capture the diff of one file against `base` (or `HEAD`).
///
/// The class is the class of the single contributing Git spawn.
pub async fn file_diff(
    root: &Path,
    path: &Path,
    base: Option<&str>,
) -> Result<GitReadFact<FileDiff>, EgggitError> {
    let rel = path.to_string_lossy().to_string();
    let out = capture_diff(root, base, &["diff", "--", &rel]).await?;
    let consistency = out.class();
    let out = out.into_value();
    Ok(GitReadFact::new(
        FileDiff {
            path: rel,
            patch: out,
        },
        consistency,
    ))
}

pub async fn validate_patch(root: &Path, patch: &str) -> Result<PatchValidation, EgggitError> {
    if !root.exists() {
        return Err(EgggitError::NotARepository(root.display().to_string()));
    }
    let root = root.to_path_buf();
    let patch = patch.to_string();
    tokio::task::spawn_blocking(move || {
        use std::io::Write;
        use std::process::Stdio;
        let argv = vec![
            "git".to_owned(),
            "apply".to_owned(),
            "--check".to_owned(),
            "-".to_owned(),
        ];
        let mut child = crate::process::GitEnvPolicy::default()
            .apply_sync(&argv, &root)
            .map_err(EgggitError::Policy)?
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| EgggitError::Io(e.to_string()))?;
        if let Some(stdin) = child.stdin.as_mut() {
            stdin
                .write_all(patch.as_bytes())
                .map_err(|e| EgggitError::Io(e.to_string()))?;
        }
        let out = child
            .wait_with_output()
            .map_err(|e| EgggitError::Io(e.to_string()))?;
        if out.status.success() {
            Ok(PatchValidation {
                valid: true,
                error: None,
            })
        } else {
            Ok(PatchValidation {
                valid: false,
                error: Some(String::from_utf8_lossy(&out.stderr).to_string()),
            })
        }
    })
    .await
    .map_err(|e| EgggitError::Join(e.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::repo_status;
    use std::process::Command;
    use tempfile::TempDir;

    fn init_repo(dir: &Path) {
        Command::new("git")
            .args(["init", "--initial-branch=main"])
            .current_dir(dir)
            .output()
            .unwrap();
        Command::new("git")
            .args(["config", "user.email", "test@example.com"])
            .current_dir(dir)
            .output()
            .unwrap();
        Command::new("git")
            .args(["config", "user.name", "Test"])
            .current_dir(dir)
            .output()
            .unwrap();
    }

    #[tokio::test(flavor = "current_thread")]
    async fn repo_status_clean() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        std::fs::write(dir.path().join("a.txt"), "hello").unwrap();
        Command::new("git")
            .args(["add", "."])
            .current_dir(dir.path())
            .output()
            .unwrap();
        Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(dir.path())
            .output()
            .unwrap();

        let s = repo_status(dir.path()).await.unwrap().into_value();
        assert_eq!(s.branch, "main");
        assert!(!s.is_dirty);
        assert!(s.commit_hash.is_some());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn repo_status_dirty() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        std::fs::write(dir.path().join("a.txt"), "hello").unwrap();
        Command::new("git")
            .args(["add", "."])
            .current_dir(dir.path())
            .output()
            .unwrap();
        Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        std::fs::write(dir.path().join("a.txt"), "changed").unwrap();

        let s = repo_status(dir.path()).await.unwrap().into_value();
        assert!(s.is_dirty);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn diff_summary_detects_changes() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        std::fs::write(dir.path().join("a.txt"), "hello").unwrap();
        Command::new("git")
            .args(["add", "."])
            .current_dir(dir.path())
            .output()
            .unwrap();
        Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        std::fs::write(dir.path().join("a.txt"), "hello world").unwrap();
        Command::new("git")
            .args(["add", "."])
            .current_dir(dir.path())
            .output()
            .unwrap();

        let s = diff_summary(dir.path(), None).await.unwrap().into_value();
        assert_eq!(s.files.len(), 1);
        assert_eq!(s.files[0].path, "a.txt");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn changed_files_after_commit() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        std::fs::write(dir.path().join("a.txt"), "hello").unwrap();
        Command::new("git")
            .args(["add", "."])
            .current_dir(dir.path())
            .output()
            .unwrap();
        Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        std::fs::write(dir.path().join("b.txt"), "new").unwrap();
        std::fs::write(dir.path().join("a.txt"), "hello!").unwrap();
        Command::new("git")
            .args(["add", "."])
            .current_dir(dir.path())
            .output()
            .unwrap();

        let files = changed_files(dir.path(), None).await.unwrap().into_value();
        let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
        assert!(paths.contains(&"a.txt"));
        assert!(paths.contains(&"b.txt"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn file_diff_returns_patch() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        std::fs::write(dir.path().join("a.txt"), "hello\n").unwrap();
        Command::new("git")
            .args(["add", "."])
            .current_dir(dir.path())
            .output()
            .unwrap();
        Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        std::fs::write(dir.path().join("a.txt"), "world\n").unwrap();

        let d = file_diff(dir.path(), std::path::Path::new("a.txt"), None)
            .await
            .unwrap()
            .into_value();
        assert_eq!(d.path, "a.txt");
        assert!(d.patch.contains("hello") || d.patch.contains("world"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn validate_patch_clean() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        std::fs::write(dir.path().join("a.txt"), "hello\n").unwrap();
        Command::new("git")
            .args(["add", "."])
            .current_dir(dir.path())
            .output()
            .unwrap();
        Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(dir.path())
            .output()
            .unwrap();

        let patch = "diff --git a/a.txt b/a.txt\nindex 0000..0000 100644\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-hello\n+world\n";
        let v = validate_patch(dir.path(), patch).await.unwrap();
        assert!(v.valid, "expected patch to validate, got: {:?}", v.error);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn validate_patch_invalid() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        let patch = "this is not a patch";
        let v = validate_patch(dir.path(), patch).await.unwrap();
        assert!(!v.valid);
        assert!(v.error.is_some());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn non_repo_errors_for_nonexistent_path() {
        let fake = std::path::PathBuf::from("/this/path/does/not/exist/xyz");
        let r = repo_status(&fake).await;
        assert!(r.is_err());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn diff_text_head_includes_unstaged_changes() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        std::fs::write(dir.path().join("a.txt"), "one\n").unwrap();
        Command::new("git")
            .args(["add", "."])
            .current_dir(dir.path())
            .output()
            .unwrap();
        Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        // Unstaged edit.
        std::fs::write(dir.path().join("a.txt"), "two\n").unwrap();

        let text = diff_text(dir.path(), DiffMode::Head)
            .await
            .unwrap()
            .into_value();
        assert!(
            text.contains("-one"),
            "expected -one in unstaged diff, got:\n{text}"
        );
        assert!(text.contains("+two"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn diff_text_staged_includes_only_staged_changes() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        std::fs::write(dir.path().join("a.txt"), "one\n").unwrap();
        Command::new("git")
            .args(["add", "."])
            .current_dir(dir.path())
            .output()
            .unwrap();
        Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        // Stage one edit and leave another unstaged.
        std::fs::write(dir.path().join("a.txt"), "two\n").unwrap();
        std::fs::write(dir.path().join("b.txt"), "brand new\n").unwrap();
        Command::new("git")
            .args(["add", "a.txt"])
            .current_dir(dir.path())
            .output()
            .unwrap();

        let text = diff_text(dir.path(), DiffMode::Staged)
            .await
            .unwrap()
            .into_value();
        assert!(text.contains("a.txt"), "staged diff should include a.txt");
        // b.txt is unstaged so it should not be in the staged slice.
        assert!(
            !text.contains("b.txt"),
            "staged diff should not include b.txt"
        );
    }

    /// A diff read on an ordinary repository must report a class a
    /// generation-bound consumer can admit.
    #[tokio::test(flavor = "current_thread")]
    async fn diff_reads_carry_a_generation_consistent_class() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        std::fs::write(dir.path().join("a.txt"), "hello").unwrap();
        Command::new("git")
            .args(["add", "."])
            .current_dir(dir.path())
            .output()
            .unwrap();
        Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        std::fs::write(dir.path().join("a.txt"), "hello world").unwrap();

        let summary = diff_summary(dir.path(), None).await.unwrap();
        assert!(
            summary.class().is_generation_consistent(),
            "a diff summary must report a generation-consistent class, got {}",
            summary.class()
        );

        let text = diff_text(dir.path(), DiffMode::Head).await.unwrap();
        assert!(
            text.class().is_generation_consistent(),
            "a diff text must report a generation-consistent class, got {}",
            text.class()
        );

        let files = changed_files(dir.path(), None).await.unwrap();
        assert!(
            files.class().is_generation_consistent(),
            "changed files must report a generation-consistent class, got {}",
            files.class()
        );

        let file = file_diff(dir.path(), std::path::Path::new("a.txt"), None)
            .await
            .unwrap();
        assert!(
            file.class().is_generation_consistent(),
            "a file diff must report a generation-consistent class, got {}",
            file.class()
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn numstat_parses_real_empty_add_and_brace_compressed_rename() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/old.rs"), "same content\n").unwrap();
        Command::new("git")
            .args(["config", "diff.renames", "true"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        Command::new("git")
            .args(["add", "."])
            .current_dir(dir.path())
            .output()
            .unwrap();
        Command::new("git")
            .args(["commit", "--quiet", "-m", "init"])
            .current_dir(dir.path())
            .output()
            .unwrap();

        std::fs::write(dir.path().join("brand_new_empty.rs"), "").unwrap();
        Command::new("git")
            .args(["mv", "src/old.rs", "src/new.rs"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        Command::new("git")
            .args(["add", "."])
            .current_dir(dir.path())
            .output()
            .unwrap();
        let output = Command::new("git")
            .args(["diff", "HEAD", "--numstat"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(output.status.success());
        let numstat = String::from_utf8(output.stdout).unwrap();
        assert!(numstat.contains("0\t0\tbrand_new_empty.rs"), "{numstat}");
        assert!(
            numstat.contains("0\t0\tsrc/{old.rs => new.rs}"),
            "{numstat}"
        );

        let summary = diff_summary(dir.path(), None).await.unwrap().into_value();
        let added = summary
            .files
            .iter()
            .find(|file| file.path == "brand_new_empty.rs")
            .unwrap();
        assert_eq!(added.kind, ChangeKind::Added);
        let renamed = summary
            .files
            .iter()
            .find(|file| file.path == "src/new.rs")
            .unwrap();
        assert_eq!(renamed.kind, ChangeKind::Renamed);
    }

    #[test]
    fn change_kind_wire_strings_are_stable() {
        // Golden test: payload strings must not change with Debug formatting.
        assert_eq!(ChangeKind::Added.as_str(), "added");
        assert_eq!(ChangeKind::Modified.as_str(), "modified");
        assert_eq!(ChangeKind::Deleted.as_str(), "deleted");
        assert_eq!(ChangeKind::Renamed.as_str(), "renamed");
        assert_eq!(ChangeKind::Copied.as_str(), "copied");
        assert_eq!(ChangeKind::Other.as_str(), "other");
    }

    fn ranges_of(pairs: &[(u32, u32)]) -> Vec<LineRange> {
        pairs
            .iter()
            .map(|&(start, end)| LineRange { start, end })
            .collect()
    }

    #[test]
    fn changed_line_parser_records_additions_context_and_multiple_hunks() {
        let diff = concat!(
            "diff --git a/src/lib.rs b/src/lib.rs\n",
            "--- a/src/lib.rs\n",
            "+++ b/src/lib.rs\n",
            "@@ -1,2 +1,3 @@\n",
            " old\n",
            "+added at two\n",
            " tail\n",
            "@@ -10,1 +11,2 @@\n",
            "-old\n",
            "+new one\n",
            "+new two\n",
        );
        let summary = parse_changed_lines(diff, 10, 256, 4096);
        assert_eq!(summary.total_files, 1);
        assert!(!summary.truncated);
        let file = &summary.files[0];
        assert_eq!(file.path, "src/lib.rs");
        assert_eq!(file.ranges, ranges_of(&[(2, 2), (11, 12)]));
        assert_eq!(file.total_ranges, 2);
        assert!(!file.truncated);
    }

    #[test]
    fn changed_line_parser_keeps_deletion_only_files_without_ranges() {
        let diff = concat!(
            "diff --git a/a.txt b/a.txt\n",
            "--- a/a.txt\n",
            "+++ b/a.txt\n",
            "@@ -1,2 +0,0 @@\n",
            "-first\n",
            "-second\n",
            "@@ -5,1 +3,0 @@\n",
            "-middle\n",
            "@@ -9,1 +7,0 @@\n",
            "-last\n",
        );
        let summary = parse_changed_lines(diff, 10, 256, 4096);
        assert_eq!(summary.total_files, 1);
        let file = &summary.files[0];
        assert_eq!(file.path, "a.txt");
        assert!(file.ranges.is_empty());
        assert_eq!(file.total_ranges, 0);
        assert!(!file.truncated);
    }

    #[test]
    fn deleting_the_last_line_does_not_mark_the_preceding_line() {
        let diff = concat!(
            "diff --git a/last.txt b/last.txt\n",
            "--- a/last.txt\n",
            "+++ b/last.txt\n",
            "@@ -2,1 +1,0 @@\n",
            "-last line\n",
        );
        let summary = parse_changed_lines(diff, 10, 256, 4096);
        assert_eq!(summary.total_files, 1);
        assert_eq!(summary.files[0].path, "last.txt");
        assert!(summary.files[0].ranges.is_empty());
        assert_eq!(summary.files[0].total_ranges, 0);
    }

    #[test]
    fn changed_line_parser_merges_adjacent_and_overlapping_ranges() {
        let diff = concat!(
            "diff --git a/a.txt b/a.txt\n",
            "--- a/a.txt\n",
            "+++ b/a.txt\n",
            "@@ -1,0 +1,2 @@\n",
            "+one\n",
            "+two\n",
            "@@ -4,0 +3,2 @@\n",
            "+three\n",
            "+four\n",
            "@@ -9 +7,2 @@\n",
            "-gone\n",
            "+seven\n",
            "+eight\n",
            "+nine\n",
        );
        let summary = parse_changed_lines(diff, 10, 256, 4096);
        let file = &summary.files[0];
        assert_eq!(file.ranges, ranges_of(&[(1, 4), (7, 9)]));
    }

    #[test]
    fn changed_line_parser_skips_deleted_and_binary_sections_and_keeps_renames() {
        let diff = concat!(
            "diff --git a/del.txt b/del.txt\n",
            "deleted file mode 100644\n",
            "--- a/del.txt\n",
            "+++ /dev/null\n",
            "@@ -1 +0,0 @@\n",
            "-gone\n",
            "diff --git a/old.txt b/new.txt\n",
            "similarity index 80%\n",
            "rename from old.txt\n",
            "rename to new.txt\n",
            "--- a/old.txt\n",
            "+++ b/new.txt\n",
            "@@ -1 +1 @@\n",
            "-old\n",
            "+new\n",
            "diff --git a/image.bin b/image.bin\n",
            "index 0000000..1111111 100644\n",
            "Binary files a/image.bin and b/image.bin differ\n",
        );
        let summary = parse_changed_lines(diff, 10, 256, 4096);
        assert_eq!(
            summary.total_files, 1,
            "a deleted file and a binary file contribute no line ranges"
        );
        assert_eq!(summary.files[0].path, "new.txt");
        assert_eq!(summary.files[0].ranges, ranges_of(&[(1, 1)]));
    }

    #[test]
    fn changed_line_parser_reports_file_and_range_truncation() {
        let diff = concat!(
            "diff --git a/a.txt b/a.txt\n",
            "--- a/a.txt\n",
            "+++ b/a.txt\n",
            "@@ -1 +1 @@\n",
            "-a\n",
            "+b\n",
            "@@ -10 +10 @@\n",
            "-c\n",
            "+d\n",
            "diff --git a/b.txt b/b.txt\n",
            "--- a/b.txt\n",
            "+++ b/b.txt\n",
            "@@ -1 +1 @@\n",
            "-e\n",
            "+f\n",
        );
        let per_range = parse_changed_lines(diff, 10, 1, 4096);
        assert_eq!(per_range.files.len(), 2);
        assert_eq!(per_range.files[0].ranges.len(), 1);
        assert_eq!(per_range.files[0].total_ranges, 2);
        assert!(per_range.files[0].truncated);

        let total_range = parse_changed_lines(diff, 10, 256, 1);
        assert_eq!(total_range.files[0].ranges, ranges_of(&[(1, 1)]));
        assert!(
            total_range.files[0].truncated,
            "a file shortened by the response-wide range cap says so"
        );
        assert!(total_range.files[1].ranges.is_empty());
        assert_eq!(total_range.files[1].total_ranges, 1);
        assert!(total_range.files[1].truncated);

        let file_cap = parse_changed_lines(diff, 1, 256, 4096);
        assert_eq!(file_cap.files.len(), 1);
        assert_eq!(file_cap.total_files, 2);
        assert!(file_cap.truncated);
    }

    fn commit_all(dir: &Path, message: &str) {
        Command::new("git")
            .args(["add", "."])
            .current_dir(dir)
            .output()
            .unwrap();
        Command::new("git")
            .args(["commit", "--quiet", "-m", message])
            .current_dir(dir)
            .output()
            .unwrap();
    }

    #[tokio::test(flavor = "current_thread")]
    async fn changed_line_ranges_reads_real_working_tree_changes() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        std::fs::write(dir.path().join("a.txt"), "one\ntwo\nthree\n").unwrap();
        std::fs::write(dir.path().join("del.txt"), "keep\nremove\n").unwrap();
        std::fs::write(dir.path().join("binary.bin"), [0u8, 1, 2, 0]).unwrap();
        std::fs::write(dir.path().join("r.txt"), "alpha\nbeta\ngamma\ndelta\n").unwrap();
        commit_all(dir.path(), "init");

        // Replace line 2, delete the final line, change binary bytes, and stage
        // a rename that also appends a line.
        std::fs::write(dir.path().join("a.txt"), "one\ntwo-changed\nthree\n").unwrap();
        std::fs::write(dir.path().join("del.txt"), "keep\n").unwrap();
        std::fs::write(dir.path().join("binary.bin"), [0u8, 3, 4, 0]).unwrap();
        Command::new("git")
            .args(["mv", "r.txt", "renamed.txt"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        let mut renamed = std::fs::read_to_string(dir.path().join("renamed.txt")).unwrap();
        renamed.push_str("epsilon\n");
        std::fs::write(dir.path().join("renamed.txt"), renamed).unwrap();

        let fact = changed_line_ranges(dir.path(), 10, 256, 4096)
            .await
            .unwrap();
        assert!(
            fact.class().is_generation_consistent(),
            "changed line ranges must report a generation-consistent class, got {}",
            fact.class()
        );
        let summary = fact.into_value();
        assert_eq!(
            summary.total_files, 3,
            "the two tracked text changes and the renamed file are listed; the binary section has no line ranges"
        );
        let find = |path: &str| {
            summary
                .files
                .iter()
                .find(|file| file.path == path)
                .unwrap_or_else(|| panic!("{path} is listed"))
        };
        assert_eq!(find("a.txt").ranges, ranges_of(&[(2, 2)]));
        assert!(
            find("del.txt").ranges.is_empty(),
            "deleting the final line does not attribute a change to the preceding line"
        );
        assert_eq!(find("del.txt").total_ranges, 0);
        assert!(!find("del.txt").truncated);
        assert_eq!(
            find("renamed.txt").ranges,
            ranges_of(&[(5, 5)]),
            "the appended line is recorded at the rename's new path"
        );
        assert!(
            summary.files.iter().all(|file| file.path != "binary.bin"),
            "a binary section carries no line ranges and is not listed as a changed-line file"
        );
    }
}
