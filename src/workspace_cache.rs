use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub use crate::context::artifact::{MAX_ARTIFACT_AGE_DAYS, MAX_ARTIFACT_TOTAL_BYTES};

const ARTIFACT_CACHE: &str = "context_artifacts";
const TEST_RUN_LOGS: &str = "test-runs";
const MILLIS_PER_DAY: i64 = 24 * 60 * 60 * 1000;
const MAX_SCAN_DEPTH: usize = 3;

/// Self-ignoring ignore file for harness runtime state. `*` keeps every
/// runtime artifact out of `git status` (including this file itself), while
/// the negations keep project-owned skills, agents and instructions visible.
const CODEGG_GITIGNORE: &str = "# CodeGG runtime state is not project source.\n*\n!skills/\n!skills/**\n!agents/\n!agents/**\n!instructions.md\n";

fn codegg_dir(workspace_root: &Path) -> PathBuf {
    workspace_root.join(".codegg")
}

fn workspace_has_git_ancestor(root: &Path) -> bool {
    let mut current = Some(root);
    while let Some(directory) = current {
        if directory.join(".git").exists() {
            return true;
        }
        current = directory.parent();
    }
    false
}

/// Write the self-ignoring `.codegg/.gitignore` when harness runtime state
/// exists inside a Git work tree. An existing file is never overwritten, and
/// a workspace outside Git gains no file.
fn ensure_codegg_gitignore(workspace_root: &Path) {
    let directory = codegg_dir(workspace_root);
    if !directory.exists() || !workspace_has_git_ancestor(workspace_root) {
        return;
    }
    let path = directory.join(".gitignore");
    if path.exists() {
        return;
    }
    let _ = std::fs::write(path, CODEGG_GITIGNORE);
}

fn age_cutoff_ms(now_ms: i64) -> i64 {
    now_ms - MAX_ARTIFACT_AGE_DAYS * MILLIS_PER_DAY
}

fn modified_ms(meta: &std::fs::Metadata, now_ms: i64) -> i64 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(now_ms)
}

fn is_artifact_file(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|extension| extension.to_str()),
        Some("json") | Some("media")
    )
}

fn files_under(dir: &Path, depth: usize, now_ms: i64, out: &mut Vec<(PathBuf, u64, i64)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = path.metadata() else {
            continue;
        };
        if meta.is_dir() {
            if depth > 0 {
                files_under(&path, depth - 1, now_ms, out);
            }
            continue;
        }
        out.push((path, meta.len(), modified_ms(&meta, now_ms)));
    }
}

fn remove_files(files: &[(PathBuf, u64, i64)]) -> usize {
    let mut reclaimed = 0;
    for (path, _, _) in files {
        if std::fs::remove_file(path).is_ok() {
            reclaimed += 1;
        }
    }
    reclaimed
}

fn artifact_cache_needs_gc(dir: &Path, cutoff_ms: i64, now_ms: i64) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    let mut total_bytes = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        if !is_artifact_file(&path) {
            continue;
        }
        let Ok(meta) = path.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        total_bytes = total_bytes.saturating_add(meta.len());
        if modified_ms(&meta, now_ms) < cutoff_ms {
            return true;
        }
    }
    total_bytes > MAX_ARTIFACT_TOTAL_BYTES
}

struct RunDir {
    path: PathBuf,
    newest_ms: i64,
    bytes: u64,
    files: Vec<(PathBuf, u64, i64)>,
}

fn run_dirs(workspace_root: &Path, now_ms: i64) -> Vec<RunDir> {
    let root = codegg_dir(workspace_root).join(TEST_RUN_LOGS);
    let Ok(entries) = std::fs::read_dir(&root) else {
        return Vec::new();
    };
    let mut dirs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let mut files = Vec::new();
        files_under(&path, MAX_SCAN_DEPTH, now_ms, &mut files);
        let newest_ms = files
            .iter()
            .map(|(_, _, modified)| *modified)
            .max()
            .unwrap_or(now_ms);
        let bytes = files.iter().map(|(_, len, _)| *len).sum();
        dirs.push(RunDir {
            path,
            newest_ms,
            bytes,
            files,
        });
    }
    dirs
}

fn protected_run_dirs(workspace_root: &Path) -> (HashSet<PathBuf>, HashSet<String>) {
    let mut paths = HashSet::new();
    let mut names = HashSet::new();
    let Ok(index) = crate::test_runner::index::load_index(workspace_root) else {
        return (paths, names);
    };
    for entry in index.runs {
        if let Some(name) = entry.log_dir.file_name().and_then(|name| name.to_str()) {
            names.insert(name.to_owned());
        }
        if let Ok(canonical) = std::fs::canonicalize(&entry.log_dir) {
            paths.insert(canonical);
        }
    }
    (paths, names)
}

fn is_protected(dir: &RunDir, paths: &HashSet<PathBuf>, names: &HashSet<String>) -> bool {
    if let Some(name) = dir.path.file_name().and_then(|name| name.to_str()) {
        if names.contains(name) {
            return true;
        }
    }
    std::fs::canonicalize(&dir.path)
        .map(|canonical| paths.contains(&canonical))
        .unwrap_or(false)
}

fn gc_test_run_logs(workspace_root: &Path, now_ms: i64) -> usize {
    let cutoff_ms = age_cutoff_ms(now_ms);
    let mut dirs = run_dirs(workspace_root, now_ms);
    dirs.sort_by_key(|dir| dir.newest_ms);
    let mut total_bytes: u64 = dirs.iter().map(|dir| dir.bytes).sum();
    let aged = dirs.iter().any(|dir| dir.newest_ms < cutoff_ms);
    if !aged && total_bytes <= MAX_ARTIFACT_TOTAL_BYTES {
        return 0;
    }
    let (protected_paths, protected_names) = protected_run_dirs(workspace_root);
    let mut reclaimed = 0;
    for dir in &dirs {
        let is_aged = dir.newest_ms < cutoff_ms;
        if !is_aged && total_bytes <= MAX_ARTIFACT_TOTAL_BYTES {
            continue;
        }
        if is_protected(dir, &protected_paths, &protected_names) {
            continue;
        }
        reclaimed += remove_files(&dir.files);
        let _ = std::fs::remove_dir_all(&dir.path);
        total_bytes = total_bytes.saturating_sub(dir.bytes);
    }
    reclaimed
}

pub fn gc_workspace_caches(workspace_root: &Path, now_ms: i64) -> usize {
    ensure_codegg_gitignore(workspace_root);
    let cutoff_ms = age_cutoff_ms(now_ms);
    let artifact_dir = codegg_dir(workspace_root).join(ARTIFACT_CACHE);
    let mut reclaimed = 0;
    if artifact_cache_needs_gc(&artifact_dir, cutoff_ms, now_ms) {
        reclaimed += crate::context::artifact::gc_context_artifacts_dir(&artifact_dir, now_ms);
    }
    reclaimed += gc_test_run_logs(workspace_root, now_ms);
    reclaimed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::FileTimes;
    use std::time::Duration;

    fn set_age(path: &Path, now_ms: i64, days: i64) {
        let file = std::fs::File::options()
            .write(true)
            .open(path)
            .expect("open for aging");
        let when =
            SystemTime::UNIX_EPOCH + Duration::from_millis((now_ms - days * MILLIS_PER_DAY) as u64);
        file.set_times(FileTimes::new().set_modified(when))
            .expect("set mtime");
    }

    fn artifact_json(created_at_ms: i64) -> String {
        serde_json::json!({
            "handle": "ctx://tool/s/0/x",
            "session_id": "s",
            "turn_index": 0,
            "tool_call_id": "x",
            "tool_name": "read",
            "kind": "tool_result",
            "created_at_ms": created_at_ms,
            "content_hash": "x",
            "redacted_content": "x",
            "raw_bytes_len": 1,
            "estimated_tokens": 1
        })
        .to_string()
    }

    #[test]
    fn an_aged_artifact_is_reclaimed_and_a_fresh_one_is_kept() {
        let workspace = tempfile::tempdir().expect("tmp");
        let cache = workspace.path().join(".codegg").join("context_artifacts");
        std::fs::create_dir_all(&cache).expect("cache dir");
        let now_ms = chrono::Utc::now().timestamp_millis();
        let old_path = cache.join("old.json");
        std::fs::write(&old_path, artifact_json(1)).expect("write old");
        set_age(&old_path, now_ms, 30);
        let new_path = cache.join("new.json");
        std::fs::write(&new_path, artifact_json(now_ms)).expect("write new");

        let reclaimed = super::gc_workspace_caches(workspace.path(), now_ms);

        assert!(!old_path.exists(), "the aged artifact must be reclaimed");
        assert!(new_path.exists(), "a fresh artifact must be kept");
        assert_eq!(reclaimed, 1, "one artifact must be reclaimed");
    }

    #[test]
    fn a_fresh_file_with_an_aged_record_survives_the_gate() {
        let workspace = tempfile::tempdir().expect("tmp");
        let cache = workspace.path().join(".codegg").join("context_artifacts");
        std::fs::create_dir_all(&cache).expect("cache dir");
        let now_ms = chrono::Utc::now().timestamp_millis();
        let path = cache.join("aged-record.json");
        std::fs::write(&path, artifact_json(1)).expect("write");

        let reclaimed = super::gc_workspace_caches(workspace.path(), now_ms);

        assert!(path.exists(), "the gate leaves a fresh file alone");
        assert_eq!(reclaimed, 0, "nothing may be reclaimed");
    }

    #[test]
    fn an_aged_run_directory_is_reclaimed_and_a_fresh_one_is_kept() {
        let workspace = tempfile::tempdir().expect("tmp");
        let runs = workspace.path().join(".codegg").join("test-runs");
        std::fs::create_dir_all(runs.join("old-run")).expect("old run");
        std::fs::create_dir_all(runs.join("new-run")).expect("new run");
        let now_ms = chrono::Utc::now().timestamp_millis();
        let old_log = runs.join("old-run").join("stdout.log");
        std::fs::write(&old_log, "old").expect("old log");
        set_age(&old_log, now_ms, 30);
        let new_log = runs.join("new-run").join("stdout.log");
        std::fs::write(&new_log, "new").expect("new log");

        let reclaimed = super::gc_workspace_caches(workspace.path(), now_ms);

        assert!(
            !runs.join("old-run").exists(),
            "the aged run directory must be reclaimed"
        );
        assert!(
            runs.join("new-run").exists(),
            "a fresh run directory must be kept"
        );
        assert_eq!(reclaimed, 1, "one run log must be reclaimed");
    }

    #[test]
    fn a_run_directory_the_index_points_at_is_kept() {
        let workspace = tempfile::tempdir().expect("tmp");
        let runs = workspace.path().join(".codegg").join("test-runs");
        let run_dir = runs.join("indexed-run");
        std::fs::create_dir_all(&run_dir).expect("run dir");
        let now_ms = chrono::Utc::now().timestamp_millis();
        let log = run_dir.join("stdout.log");
        std::fs::write(&log, "kept").expect("log");
        set_age(&log, now_ms, 30);
        let index = serde_json::json!({
            "version": 1,
            "updated_at": "",
            "runs": [{
                "run_id": "r1",
                "created_at": "",
                "status": "Passed",
                "failure_class": "Passed",
                "language": "rust",
                "scope_label": "",
                "cwd": "",
                "argv": [],
                "summary": "",
                "failures": [],
                "log_dir": run_dir.to_string_lossy(),
                "stdout_log": null,
                "stderr_log": null,
                "report_json": null
            }]
        });
        std::fs::write(runs.join("index.json"), index.to_string()).expect("write index");

        let reclaimed = super::gc_workspace_caches(workspace.path(), now_ms);

        assert!(
            run_dir.exists(),
            "a directory the index still points at must be kept"
        );
        assert_eq!(reclaimed, 0, "nothing may be reclaimed");
    }

    #[test]
    fn self_ignoring_codegg_gitignore_keeps_project_skills_visible() {
        let workspace = tempfile::tempdir().expect("tmp");
        std::fs::create_dir(workspace.path().join(".git")).expect("git dir");
        let codegg = workspace.path().join(".codegg");
        std::fs::create_dir_all(codegg.join("context_artifacts")).expect("cache");
        let now_ms = chrono::Utc::now().timestamp_millis();

        super::gc_workspace_caches(workspace.path(), now_ms);

        let ignore = codegg.join(".gitignore");
        let content = std::fs::read_to_string(&ignore).expect("ignore file");
        assert!(
            content.lines().any(|line| line == "*"),
            "runtime state is ignored"
        );
        assert!(
            content.contains("!skills/**"),
            "project skills stay visible"
        );
        assert!(
            content.contains("!agents/**"),
            "project agents stay visible"
        );
        assert!(
            content.contains("!instructions.md"),
            "project instructions stay visible"
        );
    }

    #[test]
    fn codegg_gitignore_is_not_written_outside_git_or_over_existing() {
        let outside = tempfile::tempdir().expect("tmp");
        let outside_cache = outside.path().join(".codegg").join("runs");
        std::fs::create_dir_all(&outside_cache).expect("cache");
        let now_ms = chrono::Utc::now().timestamp_millis();
        super::gc_workspace_caches(outside.path(), now_ms);
        assert!(!outside.path().join(".codegg").join(".gitignore").exists());

        let inside = tempfile::tempdir().expect("tmp");
        std::fs::create_dir(inside.path().join(".git")).expect("git dir");
        let codegg = inside.path().join(".codegg");
        std::fs::create_dir_all(codegg.join("runs")).expect("cache");
        let ignore = codegg.join(".gitignore");
        std::fs::write(&ignore, "custom user rules\n").expect("custom ignore");
        super::gc_workspace_caches(inside.path(), now_ms);
        assert_eq!(
            std::fs::read_to_string(&ignore).unwrap(),
            "custom user rules\n"
        );
    }

    #[test]
    fn agent_authored_files_under_dot_codegg_are_never_touched() {
        let workspace = tempfile::tempdir().expect("tmp");
        let codegg = workspace.path().join(".codegg");
        std::fs::create_dir_all(codegg.join("skills").join("git")).expect("skills");
        std::fs::create_dir_all(codegg.join("agents")).expect("agents");
        let now_ms = chrono::Utc::now().timestamp_millis();
        let skill = codegg.join("skills").join("git").join("SKILL.md");
        std::fs::write(&skill, "agent authored").expect("skill");
        set_age(&skill, now_ms, 30);
        let agent = codegg.join("agents").join("build.toml");
        std::fs::write(&agent, "agent authored").expect("agent");
        set_age(&agent, now_ms, 30);
        let config = codegg.join("codegg.jsonc");
        std::fs::write(&config, "{}").expect("config");
        set_age(&config, now_ms, 30);

        super::gc_workspace_caches(workspace.path(), now_ms);

        assert!(
            skill.exists(),
            "an agent-authored skill must never be reclaimed"
        );
        assert!(
            agent.exists(),
            "an agent-authored agent file must never be reclaimed"
        );
        assert!(
            config.exists(),
            "the workspace config must never be reclaimed"
        );
    }
}
