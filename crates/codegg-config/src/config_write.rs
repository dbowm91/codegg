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
    /// A YAML block could not be located without guessing.
    YamlRefused {
        path: PathBuf,
        line: usize,
        reason: String,
    },
    /// A connection ID cannot be represented as one literal key segment.
    InvalidConnectionId { id: String },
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
            ConfigWriteError::YamlRefused { path, line, reason } => {
                write!(f, "{}:{line}: {reason}", path.display())
            }
            ConfigWriteError::InvalidConnectionId { id } => {
                write!(f, "connection id `{id}` cannot contain a dot")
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
    value: Option<Value>,
}

impl ConfigDelta {
    /// A delta for one dotted key path.
    ///
    /// A dotted path is the whole vocabulary; no configuration key contains a dot.
    pub fn new(path: &str, value: Value) -> Self {
        Self::from_segments(path.split('.'), value)
    }

    /// A delta with literal path segments. Unlike `Self::new`, a segment may
    /// contain a dot; callers use this for map keys that are not path syntax.
    pub fn from_segments<I, S>(segments: I, value: Value) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            segments: segments.into_iter().map(Into::into).collect(),
            value: Some(value),
        }
    }

    /// A delta that removes the named key. Missing keys are an idempotent no-op.
    pub fn remove(path: &str) -> Self {
        Self::remove_from_segments(path.split('.'))
    }

    /// A removal whose segments are literal keys rather than dotted syntax.
    pub fn remove_from_segments<I, S>(segments: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            segments: segments.into_iter().map(Into::into).collect(),
            value: None,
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

pub fn apply_delta_to_path(
    path: &Path,
    layer: ConfigLayerKind,
    delta: &ConfigDelta,
) -> Result<WriteReceipt, ConfigWriteError> {
    if !matches!(layer, ConfigLayerKind::Global | ConfigLayerKind::Project) {
        return Err(ConfigWriteError::UnwritableLayer(layer));
    }
    check_connection_ids(std::slice::from_ref(delta))?;
    apply_to_path(
        path.to_path_buf(),
        layer,
        std::slice::from_ref(delta),
        &mut |_| {},
    )
}

/// Apply several deltas to one file in a single replace.
///
/// The same splicer, the same re-parse and the same conflict check as
/// `apply_delta_to_path`: several keys land together or not at all.
pub fn apply_deltas_to_path(
    path: &Path,
    layer: ConfigLayerKind,
    deltas: &[ConfigDelta],
) -> Result<WriteReceipt, ConfigWriteError> {
    if !matches!(layer, ConfigLayerKind::Global | ConfigLayerKind::Project) {
        return Err(ConfigWriteError::UnwritableLayer(layer));
    }
    check_connection_ids(deltas)?;
    apply_to_path(path.to_path_buf(), layer, deltas, &mut |_| {})
}

/// Apply several deltas to one layer in a single replace, so a two-key
/// preference lands together or not at all.
pub fn apply_deltas(
    layer: ConfigLayerKind,
    deltas: &[ConfigDelta],
) -> Result<WriteReceipt, ConfigWriteError> {
    check_connection_ids(deltas)?;
    let path = resolve_layer_path(layer)?;
    apply_to_path(path, layer, deltas, &mut |_| {})
}

/// A connection id cannot be represented as one literal key segment.
fn check_connection_ids(deltas: &[ConfigDelta]) -> Result<(), ConfigWriteError> {
    for delta in deltas {
        if delta
            .segments
            .first()
            .is_some_and(|segment| segment == "connections")
        {
            if let Some(id) = delta.segments.get(1).filter(|id| id.contains('.')) {
                return Err(ConfigWriteError::InvalidConnectionId { id: id.clone() });
            }
        }
    }
    Ok(())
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
        if is_yaml_path(&path) {
            String::new()
        } else {
            "{}".to_string()
        }
    } else {
        original.clone()
    };
    for delta in deltas {
        edited = if is_yaml_path(&path) {
            splice_yaml_delta(&edited, delta).map_err(|(line, reason)| {
                ConfigWriteError::YamlRefused {
                    path: path.clone(),
                    line,
                    reason,
                }
            })?
        } else {
            splice_delta(&edited, delta).map_err(|reason| ConfigWriteError::Refused {
                path: path.clone(),
                reason,
            })?
        };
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

fn is_yaml_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("yaml") || extension.eq_ignore_ascii_case("yml")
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

        if let Some((member_index, member)) = members
            .iter()
            .enumerate()
            .find(|(_, member)| member.key == *segment)
        {
            if last {
                return match &delta.value {
                    Some(value) => Ok(replace_span(
                        text,
                        member.value_start,
                        member.value_end,
                        &render_value(value),
                    )),
                    None => remove_json_member(text, &members, member_index),
                };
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

        let Some(value) = &delta.value else {
            return Ok(text.to_string());
        };
        let subtree = build_subtree(&delta.segments[depth + 1..], value);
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

fn remove_json_member(text: &str, members: &[Member], index: usize) -> Result<String, String> {
    let member = members
        .get(index)
        .ok_or_else(|| "the key could not be located".to_string())?;
    let (start, end) = if members.len() == 1 {
        (member.key_start, member.value_end)
    } else if let Some(next) = members.get(index + 1) {
        let separator = &text[member.value_end..next.key_start];
        if separator.contains("//") || separator.contains("/*") {
            return Err("removing this key would discard an adjacent comment".to_string());
        }
        (member.key_start, next.key_start)
    } else {
        let previous = &members[index - 1];
        let separator = &text[previous.value_end..member.key_start];
        if separator.contains("//") || separator.contains("/*") {
            return Err("removing this key would discard an adjacent comment".to_string());
        }
        (previous.value_end, member.value_end)
    };
    Ok(replace_span(text, start, end, ""))
}

#[derive(Clone, Copy)]
struct YamlLine<'a> {
    start: usize,
    end: usize,
    indent: usize,
    trimmed: &'a str,
}

fn yaml_lines(text: &str) -> Vec<YamlLine<'_>> {
    let mut offset = 0;
    text.split_inclusive('\n')
        .map(|raw| {
            let start = offset;
            offset += raw.len();
            let line = raw.trim_end_matches('\n').trim_end_matches('\r');
            let indent = line.bytes().take_while(|byte| *byte == b' ').count();
            YamlLine {
                start,
                end: offset,
                indent,
                trimmed: line[indent..].trim_end(),
            }
        })
        .collect()
}

fn yaml_key_and_tail(line: &str) -> Option<(String, &str)> {
    let colon = line.find(':')?;
    let raw_key = line[..colon].trim();
    if raw_key.is_empty() {
        return None;
    }
    let key = if raw_key.starts_with('"') || raw_key.starts_with('\'') {
        serde_norway::from_str::<String>(raw_key).ok()?
    } else {
        raw_key.to_string()
    };
    Some((key, line[colon + 1..].trim()))
}

fn yaml_line_is_comment_or_blank(line: YamlLine<'_>) -> bool {
    line.trimmed.is_empty() || line.trimmed.starts_with('#')
}

fn yaml_entry_block(id: &str, value: &Value) -> Result<String, String> {
    let key = serde_json::to_string(id).map_err(|error| error.to_string())?;
    let serialized = serde_norway::to_string(value).map_err(|error| error.to_string())?;
    let body = serialized
        .strip_prefix("---\n")
        .unwrap_or(&serialized)
        .trim_end_matches('\n');
    if body.starts_with('{') || body.starts_with('[') || body.is_empty() {
        Ok(format!("  {key}: {body}\n"))
    } else {
        let indented = body
            .lines()
            .map(|line| format!("    {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        Ok(format!("  {key}:\n{indented}\n"))
    }
}

/// Splice one declaration block in a block-style YAML connections map.
/// Unsupported flow, alias, and merge constructs are refused rather than
/// normalized, preserving the user's hand-formatted document.
fn splice_yaml_delta(text: &str, delta: &ConfigDelta) -> Result<String, (usize, String)> {
    let fail = |line, reason: &str| Err((line, reason.to_string()));
    if delta.segments.len() != 2 || delta.segments[0] != "connections" {
        return fail(1, "YAML writes are limited to one connections.<id> entry");
    }
    let id = &delta.segments[1];
    let lines = yaml_lines(text);
    let mut section = None;
    for (index, line) in lines.iter().enumerate() {
        if line.indent != 0 || yaml_line_is_comment_or_blank(*line) {
            continue;
        }
        if let Some((key, tail)) = yaml_key_and_tail(line.trimmed) {
            if key == "connections" {
                if section.is_some() {
                    return fail(index + 1, "duplicate connections mapping is ambiguous");
                }
                if !tail.is_empty() && !tail.starts_with('#') {
                    return fail(index + 1, "flow-style connections mapping is not editable");
                }
                section = Some(index);
            }
        }
    }

    let Some(section_start) = section else {
        let Some(value) = &delta.value else {
            return Ok(text.to_string());
        };
        let mut base = if text.trim() == "{}" {
            String::new()
        } else {
            text.to_string()
        };
        if !base.is_empty() && !base.ends_with('\n') {
            base.push('\n');
        }
        base.push_str("connections:\n");
        base.push_str(&yaml_entry_block(id, value).map_err(|reason| (1, reason))?);
        return Ok(base);
    };

    let section_end = (section_start + 1..lines.len())
        .find(|index| {
            let line = lines[*index];
            line.indent == 0 && !yaml_line_is_comment_or_blank(line)
        })
        .unwrap_or(lines.len());
    let mut entries = Vec::new();
    for (index, line) in lines
        .iter()
        .enumerate()
        .take(section_end)
        .skip(section_start + 1)
    {
        if line.trimmed.contains('\t') {
            return fail(
                index + 1,
                "tab indentation makes the connections block ambiguous",
            );
        }
        if yaml_line_is_comment_or_blank(*line) {
            continue;
        }
        if line.trimmed.starts_with("<<:")
            || line.trimmed.starts_with('&')
            || line.trimmed.starts_with('*')
            || line.trimmed.contains(" &")
        {
            return fail(
                index + 1,
                "anchors and merge keys are not editable by the YAML splicer",
            );
        }
        if line.indent == 2 {
            let Some((key, tail)) = yaml_key_and_tail(line.trimmed) else {
                return fail(index + 1, "could not locate a block-style connection key");
            };
            if (!tail.is_empty() && !tail.starts_with('#'))
                || tail.starts_with('{')
                || tail.starts_with('[')
                || tail.starts_with('&')
            {
                return fail(
                    index + 1,
                    "inline, flow-style, or anchored connection block is not editable",
                );
            }
            entries.push((index, key));
        } else if line.indent < 2 {
            return fail(
                index + 1,
                "non-canonical indentation makes the connections block ambiguous",
            );
        }
    }
    let matches: Vec<usize> = entries
        .iter()
        .filter_map(|(index, entry_id)| (entry_id == id).then_some(*index))
        .collect();
    if matches.len() > 1 {
        return fail(matches[1] + 1, "duplicate connection ID block is ambiguous");
    }

    if let Some(&entry_start) = matches.first() {
        let next_entry = entries
            .iter()
            .find_map(|(index, _)| (*index > entry_start).then_some(*index));
        let mut end_line = next_entry.unwrap_or(section_end);
        while end_line > entry_start + 1 {
            let previous = lines[end_line - 1];
            if !yaml_line_is_comment_or_blank(previous) || previous.indent > 2 {
                break;
            }
            end_line -= 1;
        }
        let end = lines.get(end_line).map_or(text.len(), |line| line.start);
        if let Some(value) = &delta.value {
            let replacement =
                yaml_entry_block(id, value).map_err(|reason| (entry_start + 1, reason))?;
            return Ok(replace_span(
                text,
                lines[entry_start].start,
                end,
                &replacement,
            ));
        }
        return Ok(replace_span(text, lines[entry_start].start, end, ""));
    }

    let Some(value) = &delta.value else {
        return Ok(text.to_string());
    };
    let insert_at = entries
        .last()
        .map(|(index, _)| {
            let mut last_content = *index;
            for (line_index, line) in lines.iter().enumerate().take(section_end).skip(*index + 1) {
                if !yaml_line_is_comment_or_blank(*line) {
                    last_content = line_index;
                }
            }
            lines[last_content].end
        })
        .unwrap_or(lines[section_start].end);
    let block = yaml_entry_block(id, value).map_err(|reason| (section_start + 1, reason))?;
    let prefix = if insert_at > 0 && !text[..insert_at].ends_with('\n') {
        "\n"
    } else {
        ""
    };
    Ok(replace_span(
        text,
        insert_at,
        insert_at,
        &format!("{prefix}{block}"),
    ))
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
        let value_matches = match &delta.value {
            Some(expected) => lookup(edited, &delta.segments) == Some(expected),
            None => lookup(edited, &delta.segments).is_none(),
        };
        if !value_matches {
            return Err(ConfigWriteError::Refused {
                path: path.to_path_buf(),
                reason: format!(
                    "'{}' did not read back as the requested change",
                    delta.path()
                ),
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
    let Some(after) = lookup(edited, parent) else {
        if delta.value.is_none() && lookup(original, parent).is_none() {
            return Ok(());
        }
        return Err(ConfigWriteError::Refused {
            path: path.to_path_buf(),
            reason: format!("'{}' lost its parent object", delta.path()),
        });
    };
    let Some(after_map) = after.as_object() else {
        let only_removed_entry = delta.value.is_none()
            && lookup(original, parent)
                .and_then(Value::as_object)
                .is_some_and(|before| before.len() == 1 && before.contains_key(leaf));
        if only_removed_entry {
            return Ok(());
        }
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
    key_start: usize,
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
            let key_start = index;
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
                key_start,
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

    fn apply_yaml(text: &str, delta: &ConfigDelta) -> String {
        let dir = tempfile::tempdir().expect("temporary directory");
        let path = dir.path().join("codegg.yaml");
        std::fs::write(&path, text).expect("seed YAML config");
        apply_to_path(
            path.clone(),
            ConfigLayerKind::Global,
            std::slice::from_ref(delta),
            &mut |_| {},
        )
        .expect("the YAML write applies");
        std::fs::read_to_string(&path).expect("read YAML back")
    }

    fn yaml_document(text: &str) -> Value {
        crate::paths::parse_config_document(text, Path::new("codegg.yaml"))
            .expect("YAML parses")
            .1
    }

    #[test]
    fn inserts_an_absent_member() {
        let out = apply_to("{}", &[ConfigDelta::string("theme.name", "solarized")]);
        assert_eq!(document(&out)["theme"]["name"], "solarized");
    }

    #[test]
    fn literal_segments_preserve_dotted_map_keys() {
        let delta = ConfigDelta::from_segments(
            ["connections", "legacy.id"],
            serde_json::json!({ "provider_kind": "openai" }),
        );
        assert_eq!(delta.segments(), ["connections", "legacy.id"]);
        let out = apply_to("{}", &[delta]);
        assert_eq!(
            document(&out)["connections"]["legacy.id"]["provider_kind"],
            "openai"
        );
    }

    #[test]
    fn connection_yaml_insert_replace_and_remove_preserve_neighbor_text() {
        let original = "# file note\nconnections:\n  first-id:\n    provider_kind: openai\n    display_name: First\n  # neighbor note\n  second-id:\n    provider_kind: anthropic\n    display_name: Second\nmodel: openai:gpt-4o\n";
        let updated = apply_yaml(
            original,
            &ConfigDelta::from_segments(
                ["connections", "first-id"],
                serde_json::json!({ "provider_kind": "google", "display_name": "Updated" }),
            ),
        );
        let parsed = yaml_document(&updated);
        assert_eq!(parsed["connections"]["first-id"]["provider_kind"], "google");
        assert_eq!(parsed["connections"]["second-id"]["display_name"], "Second");
        assert_eq!(parsed["model"], "openai:gpt-4o");
        assert!(updated.contains("# neighbor note"));
        assert!(updated.starts_with("# file note\n"));

        let inserted = apply_yaml(
            &updated,
            &ConfigDelta::from_segments(
                ["connections", "third-id"],
                serde_json::json!({ "provider_kind": "mistral", "display_name": "Third" }),
            ),
        );
        assert_eq!(
            yaml_document(&inserted)["connections"]["third-id"]["provider_kind"],
            "mistral"
        );
        assert!(inserted.contains("# neighbor note"));

        let removed = apply_yaml(
            &inserted,
            &ConfigDelta::remove_from_segments(["connections", "first-id"]),
        );
        let parsed = yaml_document(&removed);
        assert!(parsed["connections"]["first-id"].is_null());
        assert_eq!(parsed["connections"]["second-id"]["display_name"], "Second");
        assert_eq!(parsed["connections"]["third-id"]["display_name"], "Third");
        assert!(removed.contains("# neighbor note"));
        assert!(removed.contains("model: openai:gpt-4o"));
    }

    #[test]
    fn yaml_flow_mapping_refuses_with_the_source_line() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let path = dir.path().join("codegg.yaml");
        std::fs::write(&path, "connections: { one: { provider_kind: openai } }\n").unwrap();
        let error = apply_to_path(
            path,
            ConfigLayerKind::Global,
            &[ConfigDelta::from_segments(
                ["connections", "one"],
                serde_json::json!({"provider_kind":"anthropic"}),
            )],
            &mut |_| {},
        )
        .expect_err("flow mapping is refused");
        assert!(matches!(
            error,
            ConfigWriteError::YamlRefused { line: 1, .. }
        ));
    }

    #[test]
    fn dotted_connection_id_has_a_typed_write_refusal() {
        let delta = ConfigDelta::from_segments(
            ["connections", "bad.id"],
            serde_json::json!({ "provider_kind": "openai" }),
        );
        let error = apply_delta(ConfigLayerKind::Global, &delta).expect_err("dotted IDs refuse");
        assert!(matches!(error, ConfigWriteError::InvalidConnectionId { id } if id == "bad.id"));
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
    fn fresh_global_profile_writes_preferences_to_jsonc_and_existing_yaml_stays_narrow() {
        let _lock = crate::ENV_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let sandbox = tempfile::tempdir().expect("temporary config sandbox");
        let home = sandbox.path().join("home");
        let config_home = sandbox.path().join("config");
        std::fs::create_dir_all(&home).expect("isolated home directory");
        let saved = [
            ("HOME", std::env::var_os("HOME")),
            ("XDG_CONFIG_HOME", std::env::var_os("XDG_CONFIG_HOME")),
            ("APPDATA", std::env::var_os("APPDATA")),
        ];
        std::env::set_var("HOME", &home);
        std::env::set_var("XDG_CONFIG_HOME", &config_home);
        std::env::set_var("APPDATA", &config_home);

        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let config_dir = dirs::config_dir()
                .expect("isolated config directory")
                .join("codegg");
            let jsonc = config_dir.join("codegg.jsonc");
            assert_eq!(paths::global_config_path(), Some(jsonc.clone()));
            assert!(!jsonc.exists(), "fresh profile has no config candidate");

            let deltas = [
                ConfigDelta::new("vim_mode", Value::Bool(true)),
                ConfigDelta::string_map("panel_layout", [("editor", "right")]),
            ];
            let receipt = apply_deltas(ConfigLayerKind::Global, &deltas)
                .expect("fresh-profile preference write applies");
            assert_eq!(receipt.path, jsonc);
            assert!(receipt.created);
            let written = std::fs::read_to_string(&jsonc).expect("read new global config");
            let parsed: crate::schema::Config =
                serde_json::from_str(&written).expect("written config parses as Config");
            assert_eq!(parsed.vim_mode, Some(true));
            assert_eq!(
                parsed
                    .panel_layout
                    .as_ref()
                    .and_then(|layout| layout.get("editor"))
                    .map(String::as_str),
                Some("right")
            );

            std::fs::remove_file(&jsonc).expect("remove JSONC to isolate YAML precedence");
            let yaml = config_dir.join("codegg.yaml");
            let original_yaml = "version: 1\n";
            std::fs::write(&yaml, original_yaml).expect("existing YAML config");
            assert_eq!(paths::global_config_path(), Some(yaml.clone()));
            let error = apply_deltas(ConfigLayerKind::Global, &deltas)
                .expect_err("preference writes remain outside the narrow YAML contract");
            assert!(matches!(error, ConfigWriteError::YamlRefused { .. }));
            assert_eq!(
                std::fs::read_to_string(&yaml).expect("read back existing YAML"),
                original_yaml
            );
            assert!(
                !jsonc.exists(),
                "a YAML refusal does not create JSONC fallback"
            );
        }));

        for (name, value) in saved {
            match value {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
        }
        outcome.expect("isolated global writes keep their format contract");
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
