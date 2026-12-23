//! Reusable assertions that test artifacts do not contain credential sentinels.

/// Prefix for unique credential sentinels used in test fixtures.
pub const SENTINEL_PREFIX: &str = "CODEGG_TEST_SECRET_";

/// Generate a unique sentinel with the supplied label.
pub fn unique_sentinel(label: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static SENTINEL_COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let sequence = SENTINEL_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{SENTINEL_PREFIX}{label}_{nanos}_{sequence}")
}

/// Assert that supplied text surfaces contain no sentinel; report each failing surface.
pub fn assert_no_credentials_in<I, S>(sentinel: &str, surfaces: Vec<(&str, S)>)
where
    I: AsRef<str>,
    S: IntoIterator<Item = I>,
{
    let mut failures: Vec<String> = Vec::new();
    for (label, surface) in surfaces {
        for (i, value) in surface.into_iter().enumerate() {
            let s = value.as_ref();
            if s.contains(sentinel) {
                let pos = s.find(sentinel).unwrap();
                let preview = &s[pos..s.len().min(pos + 32)];
                failures.push(format!(
                    "  surface={label} entry[{i}]: contains sentinel ({preview:?})"
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "credential leak detected in {} surface(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Return the bytes of each regular file below `root`.
pub fn collect_bytes_recursive(root: &std::path::Path) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    collect_bytes_inner(root, &mut out);
    out
}

fn collect_bytes_inner(dir: &std::path::Path, out: &mut Vec<Vec<u8>>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            collect_bytes_inner(&path, out);
        } else if ft.is_file() {
            if let Ok(bytes) = std::fs::read(&path) {
                out.push(bytes);
            }
        }
    }
}
