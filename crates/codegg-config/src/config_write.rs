//! Delta writes against one configuration layer.
//!
//! The file text is spliced at the named value's span, re-parsed, checked
//! against the pre-edit document, and replaced atomically, so comments,
//! untouched keys and ${VAR} references all survive a write.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::error::ConfigError;
use crate::paths::{self, ConfigLayerKind};
use crate::schema::write_atomic;

/// Why a configuration write was refused.
#[derive(Debug)]
pub enum ConfigWriteError {
    /// The layer has no writable file.
    MissingLayer(ConfigLayerKind),
    /// Only the global and project layers are writable.
    UnwritableLayer(ConfigLayerKind),
    /// Reading, creating the parent directory, or replacing the file failed.
    Io {
        path: PathBuf,
        error: std::io::Error,
    },
    /// The file could not be parsed, or the splicer met a construct it cannot preserve.
    Parse { path: PathBuf, detail: String },
    /// The file changed between the read and the replace.
    Conflict { path: PathBuf },
    /// A write that would have changed something the caller did not name.
    Refused { path: PathBuf, reason: String },
    /// No key was named.
    EmptyDelta,
}

impl std::fmt::Display for ConfigWriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigWriteError::MissingLayer(layer) => {
                write!(f, "no {layer} configuration file to write")
            }
            ConfigWriteError::UnwritableLayer(layer) => {
                write!(f, "the {layer} configuration layer is not writable")
            }
            ConfigWriteError::Io { path, error } => {
                write!(f, "{}: {error}", path.display())
            }
            ConfigWriteError::Parse { path, detail } => {
                write!(f, "{}: {detail}", path.display())
            }
            ConfigWriteError::Conflict { path } => write!(
                f,
                "{}: the file changed while it was being edited; the write was refused",
                path.display()
            ),
            ConfigWriteError::Refused { path, reason } => {
                write!(f, "{}: {reason}", path.display())
            }
            ConfigWriteError::EmptyDelta => {
                f.write_str("a configuration write names at least one key")
            }
        }
    }
}

impl std::error::Error for ConfigWriteError {}

impl From<ConfigWriteError> for ConfigError {
    fn from(error: ConfigWriteError) -> Self {
        match error {
            ConfigWriteError::Parse { path, detail } => {
                ConfigError::Parse(format!("{}: {detail}", path.display()))
            }
            other => ConfigError::Invalid(other.to_string()),
        }
    }
}

/// One dotted key path and the value to put there.
///
/// The value is a document value, not a serialized string.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigDelta {
    segments: Vec<String>,
    value: Value,
}

impl ConfigDelta {
    /// A delta for one dotted key path.
    ///
    /// A dotted path is the whole vocabulary; no configuration key contains a dot.
    pub fn new(path: &str, value: Value) -> Self {
        Self {
            segments: path.split('.').map(str::to_string).collect(),
            value,
        }
    }

    pub fn string(path: &str, value: impl Into<String>) -> Self {
        Self::new(path, Value::String(value.into()))
    }

    pub fn string_map<I, K, V>(path: &str, entries: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        let map = entries
            .into_iter()
            .map(|(key, value)| (key.into(), Value::String(value.into())))
            .collect();
        Self::new(path, Value::Object(map))
    }

    pub fn string_array<I, S>(path: &str, values: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let array = values
            .into_iter()
            .map(|value| Value::String(value.into()))
            .collect();
        Self::new(path, Value::Array(array))
    }

    pub fn path(&self) -> String {
        self.segments.join(".")
    }

    pub fn segments(&self) -> &[String] {
        &self.segments
    }
}

/// What one write did, so a caller can report the layer and the keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteReceipt {
    pub path: PathBuf,
    pub layer: ConfigLayerKind,
    pub keys: Vec<String>,
    /// True when the write created the file rather than editing one.
    pub created: bool,
}

/// Apply one delta to one layer.
pub fn apply_delta(
    layer: ConfigLayerKind,
    delta: &ConfigDelta,
) -> Result<WriteReceipt, ConfigWriteError> {
    apply_deltas(layer, std::slice::from_ref(delta))
}

/// Apply several deltas to one layer in a single replace, so a two-key
/// preference lands together or not at all.
pub fn apply_deltas(
    layer: ConfigLayerKind,
    deltas: &[ConfigDelta],
) -> Result<WriteReceipt, ConfigWriteError> {
    let path = resolve_layer_path(layer)?;
    apply_to_path(path, layer, deltas, &mut |_| {})
}

fn resolve_layer_path(layer: ConfigLayerKind) -> Result<PathBuf, ConfigWriteError> {
    match layer {
        ConfigLayerKind::Global => {
            paths::global_config_path().ok_or(ConfigWriteError::MissingLayer(layer))
        }
        ConfigLayerKind::Project => {
            paths::find_project_config().ok_or(ConfigWriteError::MissingLayer(layer))
        }
        other => Err(ConfigWriteError::UnwritableLayer(other)),
    }
}

/// The write, with a seam the conflict test uses.
fn apply_to_path(
    path: PathBuf,
    layer: ConfigLayerKind,
    deltas: &[ConfigDelta],
    before_write: &mut dyn FnMut(&Path),
) -> Result<WriteReceipt, ConfigWriteError> {
    if deltas.is_empty() {
        return Err(ConfigWriteError::EmptyDelta);
    }

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| ConfigWriteError::Io {
            path: parent.to_path_buf(),
            error,
        })?;
    }

    let existed = path.exists();
    let original = if existed {
        std::fs::read_to_string(&path).map_err(|error| ConfigWriteError::Io {
            path: path.clone(),
            error,
        })?
    } else {
        String::new()
    };

    // Parsed first, so an unreadable file is refused rather than overwritten.
    let original_document = parse_document(&original, &path)?;

    let mut edited = if original.trim().is_empty() {
        "{}".to_string()
    } else {
        original.clone()
    };
    for delta in deltas {
        edited = splice_delta(&edited, delta).map_err(|reason| ConfigWriteError::Refused {
            path: path.clone(),
            reason,
        })?;
    }

    let edited_document = parse_document(&edited, &path)?;
    verify_documents(&original_document, &edited_document, deltas, &path)?;

    before_write(&path);
    let current = std::fs::read_to_string(&path).ok();
    let unchanged = if existed {
        current.as_deref() == Some(original.as_str())
    } else {
        current.is_none()
    };
    if !unchanged {
        return Err(ConfigWriteError::Conflict { path });
    }

    write_atomic(&path, &edited).map_err(|error| ConfigWriteError::Io {
        path: path.clone(),
        error,
    })?;

    Ok(WriteReceipt {
        keys: deltas.iter().map(ConfigDelta::path).collect(),
        layer,
        path,
        created: !existed,
    })
}

fn parse_document(text: &str, path: &Path) -> Result<Value, ConfigWriteError> {
    if text.trim().is_empty() {
        return Ok(Value::Object(serde_json::Map::new()));
    }
    // Raw text only: interpolation lives in load_config_document.
    paths::parse_config_document(text, path)
        .map(|(_config, document)| document)
        .map_err(|error| ConfigWriteError::Parse {
            path: path.to_path_buf(),
            detail: error.to_string(),
        })
}

/// Replace the span of the delta's value, or add the missing member.
///
/// Nothing else in the text is re-rendered.
fn splice_delta(text: &str, delta: &ConfigDelta) -> Result<String, String> {
    let scanner = Scanner {
        bytes: text.as_bytes(),
    };
    let root = scanner.skip_trivia(0);
    if scanner.at(root) != Some(b'{') {
        return Err("the file's top level is not an object".to_string());
    }

    let mut cursor = root;
    for (depth, segment) in delta.segments.iter().enumerate() {
        let last = depth + 1 == delta.segments.len();
        let members = scanner
            .members(cursor)
            .ok_or_else(|| format!("could not read the object holding '{segment}'"))?;

        if let Some(member) = members.iter().find(|member| member.key == *segment) {
            if last {
                return Ok(replace_span(
                    text,
                    member.value_start,
                    member.value_end,
                    &render_value(&delta.value),
                ));
            }
            let inner = scanner.skip_trivia(member.value_start);
            if scanner.at(inner) != Some(b'{') {
                return Err(format!(
                    "'{segment}' is not an object, so '{}' cannot be written beneath it",
                    delta.path()
                ));
            }
            cursor = inner;
            continue;
        }

        let subtree = build_subtree(&delta.segments[depth + 1..], &delta.value);
        let separator = if members.is_empty() { "" } else { ", " };
        let insertion = format!("{separator}\"{segment}\": {}", render_value(&subtree));
        let insert_at = match members.last() {
            Some(member) => member.value_end,
            None => cursor + 1,
        };
        let mut out = String::with_capacity(text.len() + insertion.len());
        out.push_str(&text[..insert_at]);
        out.push_str(&insertion);
        out.push_str(&text[insert_at..]);
        return Ok(out);
    }

    Err("a configuration delta needs at least one key".to_string())
}

fn replace_span(text: &str, start: usize, end: usize, with: &str) -> String {
    let mut out = String::with_capacity(text.len() + with.len());
    out.push_str(&text[..start]);
    out.push_str(with);
    out.push_str(&text[end..]);
    out
}

/// Wrap the value in the objects its remaining path segments name.
///
/// The segments here are the ones *below* the key the caller is inserting;
/// that key is written by the caller, so it must not be wrapped twice.
fn build_subtree(segments: &[String], value: &Value) -> Value {
    let mut current = value.clone();
    for segment in segments.iter().rev() {
        let mut map = serde_json::Map::new();
        map.insert(segment.clone(), current);
        current = Value::Object(map);
    }
    current
}

fn render_value(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".to_string())
}

/// Refuse a write that would change anything the caller did not name.
fn verify_documents(
    original: &Value,
    edited: &Value,
    deltas: &[ConfigDelta],
    path: &Path,
) -> Result<(), ConfigWriteError> {
    for delta in deltas {
        if lookup(edited, &delta.segments) != Some(&delta.value) {
            return Err(ConfigWriteError::Refused {
                path: path.to_path_buf(),
                reason: format!("'{}' did not read back as the value written", delta.path()),
            });
        }
        verify_siblings(original, edited, delta, path)?;
    }

    let touched: HashSet<&str> = deltas
        .iter()
        .filter_map(|delta| delta.segments.first().map(String::as_str))
        .collect();
    let (Some(original_map), Some(edited_map)) = (original.as_object(), edited.as_object()) else {
        return Err(ConfigWriteError::Refused {
            path: path.to_path_buf(),
            reason: "the file's top level is not an object".to_string(),
        });
    };
    for (key, value) in original_map {
        if touched.contains(key.as_str()) {
            continue;
        }
        if edited_map.get(key) != Some(value) {
            return Err(ConfigWriteError::Refused {
                path: path.to_path_buf(),
                reason: format!("writing would have changed the unrelated key '{key}'"),
            });
        }
    }
    for key in edited_map.keys() {
        if !original_map.contains_key(key) && !touched.contains(key.as_str()) {
            return Err(ConfigWriteError::Refused {
                path: path.to_path_buf(),
                reason: format!("writing would have added the unrelated key '{key}'"),
            });
        }
    }
    Ok(())
}

/// Every sibling of the delta's leaf must survive; a top-level comparison
/// cannot see one inside the section being edited.
fn verify_siblings(
    original: &Value,
    edited: &Value,
    delta: &ConfigDelta,
    path: &Path,
) -> Result<(), ConfigWriteError> {
    if delta.segments.len() < 2 {
        return Ok(());
    }
    let parent = &delta.segments[..delta.segments.len() - 1];
    let leaf = delta
        .segments
        .last()
        .map(String::as_str)
        .unwrap_or_default();
    let after = lookup(edited, parent).ok_or_else(|| ConfigWriteError::Refused {
        path: path.to_path_buf(),
        reason: format!("'{}' lost its parent object", delta.path()),
    })?;
    let Some(after_map) = after.as_object() else {
        return Err(ConfigWriteError::Refused {
            path: path.to_path_buf(),
            reason: format!("'{}' is not an object", parent.join(".")),
        });
    };
    let Some(before_map) = lookup(original, parent).and_then(Value::as_object) else {
        return Ok(());
    };
    for (key, value) in before_map {
        if key == leaf {
            continue;
        }
        if after_map.get(key) != Some(value) {
            return Err(ConfigWriteError::Refused {
                path: path.to_path_buf(),
                reason: format!(
                    "writing '{}' would have changed the sibling key '{}.{key}'",
                    delta.path(),
                    parent.join(".")
                ),
            });
        }
    }
    for key in after_map.keys() {
        if key != leaf && !before_map.contains_key(key) {
            return Err(ConfigWriteError::Refused {
                path: path.to_path_buf(),
                reason: format!(
                    "writing '{}' would have added the sibling key '{}.{key}'",
                    delta.path(),
                    parent.join(".")
                ),
            });
        }
    }
    Ok(())
}

fn lookup<'a>(value: &'a Value, segments: &[String]) -> Option<&'a Value> {
    let mut current = value;
    for segment in segments {
        current = current.as_object()?.get(segment)?;
    }
    Some(current)
}

struct Member {
    key: String,
    value_start: usize,
    value_end: usize,
}

/// A string- and comment-aware scan of the raw text.
///
/// It locates spans only; the document comes from the crate's own parser.
struct Scanner<'a> {
    bytes: &'a [u8],
}

impl<'a> Scanner<'a> {
    fn at(&self, index: usize) -> Option<u8> {
        self.bytes.get(index).copied()
    }

    fn skip_trivia(&self, mut index: usize) -> usize {
        loop {
            match self.at(index) {
                Some(byte) if byte.is_ascii_whitespace() => index += 1,
                Some(b'/') => match self.at(index + 1) {
                    Some(b'/') => {
                        index += 2;
                        while let Some(byte) = self.at(index) {
                            index += 1;
                            if byte == b'\n' {
                                break;
                            }
                        }
                    }
                    Some(b'*') => {
                        index += 2;
                        while let Some(byte) = self.at(index) {
                            if byte == b'*' && self.at(index + 1) == Some(b'/') {
                                index += 2;
                                break;
                            }
                            index += 1;
                        }
                    }
                    _ => return index,
                },
                _ => return index,
            }
        }
    }

    fn string_end(&self, start: usize) -> Option<usize> {
        let quote = self.at(start)?;
        if quote != b'"' && quote != b'\'' {
            return None;
        }
        let mut index = start + 1;
        while let Some(byte) = self.at(index) {
            if byte == b'\\' {
                index += 2;
                continue;
            }
            index += 1;
            if byte == quote {
                return Some(index);
            }
        }
        None
    }

    /// The index one past the value that starts at the given offset.
    fn value_end(&self, start: usize) -> Option<usize> {
        match self.at(start)? {
            b'"' | b'\'' => self.string_end(start),
            b'{' => self.closing(start, b'{', b'}'),
            b'[' => self.closing(start, b'[', b']'),
            _ => {
                let mut index = start;
                while let Some(byte) = self.at(index) {
                    if byte == b',' || byte == b'}' || byte == b']' {
                        break;
                    }
                    if byte == b'/' && matches!(self.at(index + 1), Some(b'/') | Some(b'*')) {
                        break;
                    }
                    index += 1;
                }
                let mut end = index;
                while end > start
                    && self
                        .at(end - 1)
                        .is_some_and(|byte| byte.is_ascii_whitespace())
                {
                    end -= 1;
                }
                Some(end)
            }
        }
    }

    fn closing(&self, start: usize, open: u8, close: u8) -> Option<usize> {
        let mut depth = 0usize;
        let mut index = start;
        while let Some(byte) = self.at(index) {
            if byte == b'"' || byte == b'\'' {
                index = self.string_end(index)?;
                continue;
            }
            if byte == b'/' && matches!(self.at(index + 1), Some(b'/') | Some(b'*')) {
                index = self.skip_trivia(index);
                continue;
            }
            if byte == open {
                depth += 1;
            } else if byte == close {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(index + 1);
                }
            }
            index += 1;
        }
        None
    }

    fn key_end(&self, start: usize) -> Option<(String, usize)> {
        match self.at(start)? {
            b'"' | b'\'' => {
                let end = self.string_end(start)?;
                let raw = std::str::from_utf8(self.bytes.get(start + 1..end - 1)?).ok()?;
                Some((unescape_key(raw), end))
            }
            _ => {
                let mut index = start;
                while let Some(byte) = self.at(index) {
                    if byte == b':' || byte.is_ascii_whitespace() {
                        break;
                    }
                    index += 1;
                }
                if index == start {
                    return None;
                }
                let raw = std::str::from_utf8(self.bytes.get(start..index)?).ok()?;
                Some((raw.to_string(), index))
            }
        }
    }

    fn members(&self, object_start: usize) -> Option<Vec<Member>> {
        let close = self.closing(object_start, b'{', b'}')?;
        let mut members = Vec::new();
        let mut index = object_start + 1;
        loop {
            index = self.skip_trivia(index);
            if index + 1 >= close || self.at(index) == Some(b'}') {
                break;
            }
            let (key, after_key) = self.key_end(index)?;
            index = self.skip_trivia(after_key);
            if self.at(index)? != b':' {
                return None;
            }
            index = self.skip_trivia(index + 1);
            let value_start = index;
            let value_end = self.value_end(value_start)?;
            members.push(Member {
                key,
                value_start,
                value_end,
            });
            index = self.skip_trivia(value_end);
            if self.at(index) == Some(b',') {
                index += 1;
                continue;
            }
            break;
        }
        Some(members)
    }
}

fn unescape_key(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(character) = chars.next() {
        if character != '\\' {
            out.push(character);
            continue;
        }
        match chars.next() {
            Some(escaped @ ('"' | '\'' | '\\' | '/')) => out.push(escaped),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply_to(text: &str, deltas: &[ConfigDelta]) -> String {
        let dir = tempfile::tempdir().expect("temporary directory");
        let path = dir.path().join("codegg.jsonc");
        std::fs::write(&path, text).expect("seed config");
        apply_to_path(path.clone(), ConfigLayerKind::Global, deltas, &mut |_| {})
            .expect("the write applies");
        std::fs::read_to_string(&path).expect("read back")
    }

    fn document(text: &str) -> Value {
        crate::paths::parse_config_document(text, Path::new("codegg.jsonc"))
            .expect("parses")
            .1
    }

    #[test]
    fn inserts_an_absent_member() {
        let out = apply_to("{}", &[ConfigDelta::string("theme.name", "solarized")]);
        assert_eq!(document(&out)["theme"]["name"], "solarized");
    }

    #[test]
    fn replaces_a_present_scalar_without_touching_its_neighbour() {
        let out = apply_to(
            "{\n  \"theme\": { \"name\": \"old\" },\n  \"model\": \"keep-me\"\n}\n",
            &[ConfigDelta::string("theme.name", "new")],
        );
        let parsed = document(&out);
        assert_eq!(parsed["theme"]["name"], "new");
        assert_eq!(parsed["model"], "keep-me");
        assert!(out.contains("\n  \"model\": \"keep-me\"\n"));
    }

    #[test]
    fn replaces_a_nested_key() {
        let out = apply_to(
            "{\"session_panel\": {\"sections\": [\"a\"]}}",
            &[ConfigDelta::string_array(
                "session_panel.sections",
                ["b", "c"],
            )],
        );
        assert_eq!(
            document(&out)["session_panel"]["sections"],
            serde_json::json!(["b", "c"])
        );
    }

    #[test]
    fn inserts_beside_a_trailing_comma() {
        let out = apply_to(
            "{\"theme\": {\"name\": \"a\",},}",
            &[ConfigDelta::string("theme.source", "auto")],
        );
        let parsed = document(&out);
        assert_eq!(parsed["theme"]["name"], "a");
        assert_eq!(parsed["theme"]["source"], "auto");
    }

    #[test]
    fn keeps_a_line_comment_that_follows_the_edited_member() {
        let out = apply_to(
            "{\"theme\": {\"name\": \"old\" // keep me\n}}",
            &[ConfigDelta::string("theme.name", "new")],
        );
        assert!(out.contains("// keep me"));
        assert_eq!(document(&out)["theme"]["name"], "new");
    }

    #[test]
    fn keeps_a_block_comment_above_the_edited_section() {
        let out = apply_to(
            "{\n  /* header note */\n  \"theme\": {\"name\": \"old\"}\n}\n",
            &[ConfigDelta::string("theme.name", "new")],
        );
        assert!(out.contains("/* header note */"));
        assert_eq!(document(&out)["theme"]["name"], "new");
    }

    #[test]
    fn is_not_confused_by_a_brace_inside_a_string() {
        let out = apply_to(
            "{\"theme\": {\"name\": \"a}b\"}, \"model\": \"m\"}",
            &[ConfigDelta::string("theme.name", "c}d")],
        );
        let parsed = document(&out);
        assert_eq!(parsed["theme"]["name"], "c}d");
        assert_eq!(parsed["model"], "m");
    }

    #[test]
    fn writes_two_keys_in_one_delta() {
        let out = apply_to(
            "{\"panel_placement\": \"right\", \"theme\": {\"name\": \"t\"}}",
            &[
                ConfigDelta::string("panel_placement", "left"),
                ConfigDelta::string_map("panel_layout", [("files", "bottom")]),
            ],
        );
        let parsed = document(&out);
        assert_eq!(parsed["panel_placement"], "left");
        assert_eq!(parsed["panel_layout"]["files"], "bottom");
        assert_eq!(parsed["theme"]["name"], "t");
    }

    #[test]
    fn never_writes_an_interpolated_value() {
        let original = "{\"model\": \"${C001_TEST_VAR}\", \"theme\": {\"name\": \"old\"}}";
        let out = apply_to(original, &[ConfigDelta::string("theme.name", "new")]);
        assert!(out.contains("${C001_TEST_VAR}"));
        assert_eq!(document(&out)["model"], "${C001_TEST_VAR}");
    }

    #[test]
    fn refuses_a_write_that_would_change_an_unrelated_key() {
        let original = document("{\"model\": \"m\", \"theme\": {\"name\": \"old\"}}");
        let edited = document("{\"theme\": {\"name\": \"new\"}}");
        let delta = ConfigDelta::string("theme.name", "new");
        let error = verify_documents(
            &original,
            &edited,
            std::slice::from_ref(&delta),
            Path::new("codegg.jsonc"),
        )
        .expect_err("a dropped sibling key is refused");
        assert!(error.to_string().contains("unrelated key 'model'"));
    }

    #[test]
    fn refuses_a_write_that_would_clobber_a_sibling_inside_the_section() {
        let original = document("{\"theme\": {\"name\": \"old\", \"source\": \"auto\"}}");
        let edited = document("{\"theme\": {\"name\": \"new\"}}");
        let delta = ConfigDelta::string("theme.name", "new");
        let error = verify_documents(
            &original,
            &edited,
            std::slice::from_ref(&delta),
            Path::new("codegg.jsonc"),
        )
        .expect_err("a clobbered sibling is refused");
        assert!(error.to_string().contains("sibling key 'theme.source'"));
    }

    #[test]
    fn refuses_when_the_file_moved_between_read_and_write() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let path = dir.path().join("codegg.jsonc");
        let hand_edit = "{\"theme\": {\"name\": \"hand-edit\"}}";
        std::fs::write(&path, "{\"theme\": {\"name\": \"old\"}}").expect("seed config");
        let delta = ConfigDelta::string("theme.name", "new");
        let error = apply_to_path(
            path.clone(),
            ConfigLayerKind::Global,
            std::slice::from_ref(&delta),
            &mut |target: &Path| {
                std::fs::write(target, hand_edit).expect("concurrent hand edit");
            },
        )
        .expect_err("the race is refused");
        assert!(matches!(error, ConfigWriteError::Conflict { .. }));
        assert_eq!(
            std::fs::read_to_string(&path).expect("read back"),
            hand_edit
        );
    }

    #[test]
    fn creates_the_file_when_the_layer_holds_none() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let path = dir.path().join("codegg.jsonc");
        let delta = ConfigDelta::string("theme.name", "fresh");
        let receipt = apply_to_path(
            path.clone(),
            ConfigLayerKind::Global,
            std::slice::from_ref(&delta),
            &mut |_| {},
        )
        .expect("the write applies");
        assert!(receipt.created);
        assert_eq!(receipt.keys, vec!["theme.name".to_string()]);
        assert_eq!(
            document(&std::fs::read_to_string(&path).expect("read back"))["theme"]["name"],
            "fresh"
        );
    }

    #[test]
    fn refuses_a_file_it_cannot_parse_instead_of_writing_over_it() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let path = dir.path().join("codegg.jsonc");
        let broken = "{ this is not json5 ";
        std::fs::write(&path, broken).expect("seed broken config");
        let delta = ConfigDelta::string("theme.name", "new");
        let error = apply_to_path(
            path.clone(),
            ConfigLayerKind::Global,
            std::slice::from_ref(&delta),
            &mut |_| {},
        )
        .expect_err("an unparsable file is refused");
        assert!(matches!(error, ConfigWriteError::Parse { .. }));
        assert_eq!(std::fs::read_to_string(&path).expect("read back"), broken);
    }

    #[test]
    fn a_global_write_leaves_the_project_layer_and_the_variable_alone() {
        let _lock = crate::ENV_LOCK.lock().unwrap();
        let sandbox = tempfile::tempdir().expect("temporary sandbox");
        let home = sandbox.path().join("home");
        let project = sandbox.path().join("project");
        let global_dir = home.join("Library/Application Support/codegg");
        std::fs::create_dir_all(&global_dir).expect("global directory");
        std::fs::create_dir_all(project.join(".codegg")).expect("project directory");
        let global = global_dir.join("codegg.jsonc");
        let project_config = project.join(".codegg/codegg.jsonc");
        std::fs::write(
            &global,
            "{\n  // keep this comment\n  \"theme\": { \"name\": \"old\" },\n  \"model\": \"${C001_E2E_VAR}\"\n}\n",
        )
        .expect("seed global config");
        std::fs::write(&project_config, "{ \"panel_placement\": \"left\" }\n")
            .expect("seed project config");
        let project_before = std::fs::read_to_string(&project_config).expect("read project");

        let saved = [
            ("HOME", std::env::var_os("HOME")),
            ("CODEGG_DAEMON_HOME", std::env::var_os("CODEGG_DAEMON_HOME")),
            ("CODEGG_DATA_HOME", std::env::var_os("CODEGG_DATA_HOME")),
            ("C001_E2E_VAR", std::env::var_os("C001_E2E_VAR")),
        ];
        let original_cwd = std::env::current_dir().expect("current directory");
        std::env::set_var("HOME", &home);
        std::env::set_var("CODEGG_DAEMON_HOME", sandbox.path().join("daemon"));
        std::env::set_var("CODEGG_DATA_HOME", sandbox.path().join("data"));
        std::env::set_var("C001_E2E_VAR", "synthetic-e2e-value");
        std::env::remove_var("CODEGG_TUI_CONFIG");
        std::env::set_current_dir(&project).expect("isolated project cwd");

        let outcome = std::panic::catch_unwind(|| {
            apply_delta(
                ConfigLayerKind::Global,
                &ConfigDelta::string("theme.name", "new"),
            )
            .expect("the global write applies");
            let after = std::fs::read_to_string(&global).expect("read global");
            assert!(after.contains("// keep this comment"));
            assert!(after.contains("${C001_E2E_VAR}"));
            assert!(!after.contains("synthetic-e2e-value"));
            assert!(!after.contains("panel_placement"));
            assert_eq!(document(&after)["theme"]["name"], "new");
            assert_eq!(
                std::fs::read_to_string(&project_config).expect("read project"),
                project_before
            );
        });

        std::env::set_current_dir(original_cwd).expect("restore current directory");
        std::env::remove_var("CODEGG_TUI_CONFIG");
        for (name, value) in saved {
            match value {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
        }
        outcome.expect("the isolated write assertions hold");
    }
}
