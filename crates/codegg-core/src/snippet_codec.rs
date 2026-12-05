//! Read and write a snip-it library with this crate's `toml` version.
//!
//! The reader is stricter than `snp`: a mixed container spelling, invalid TOML,
//! a missing or repeated id, or an over-bound command is refused by name while
//! its siblings still import.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use snip_format::{Snippet, Snippets};
use thiserror::Error;

/// The import bound for one record's `command`; the store's admission bound is
/// the same number in `crates/codegg-core/src/snippets/mod.rs`.
pub const MAX_COMMAND_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusedField {
    Id,
    Command,
}

impl RefusedField {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Id => "id",
            Self::Command => "command",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefusalReason {
    MissingId,
    DuplicateId { id: String, first_index: usize },
    CommandTooLong { bytes: usize, max_bytes: usize },
    CommandContainsNul,
}

impl RefusalReason {
    pub fn field(&self) -> RefusedField {
        match self {
            Self::MissingId | Self::DuplicateId { .. } => RefusedField::Id,
            Self::CommandTooLong { .. } | Self::CommandContainsNul => RefusedField::Command,
        }
    }

    pub fn message(&self, index: usize, name: &str) -> String {
        match self {
            Self::MissingId => format!(
                "record {index} ({name}) has no id; an imported id is stored verbatim and this \
                 reader never mints one"
            ),
            Self::DuplicateId { id, first_index } => format!(
                "record {index} ({name}) repeats id {id:?}, already carried by record \
                 {first_index}; a duplicate id is refused rather than re-keyed"
            ),
            Self::CommandTooLong { bytes, max_bytes } => format!(
                "record {index} ({name}) command is {bytes} bytes, over the \
                 {max_bytes}-byte import bound"
            ),
            Self::CommandContainsNul => {
                format!("record {index} ({name}) command contains a NUL byte")
            }
        }
    }
}

/// One record the reader refused, with the field and the sentence naming it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedRecord {
    pub index: usize,
    pub name: String,
    pub field: RefusedField,
    pub reason: RefusalReason,
    pub message: String,
}

impl RefusedRecord {
    fn new(index: usize, name: String, reason: RefusalReason) -> Self {
        let field = reason.field();
        let message = reason.message(index, &name);
        Self {
            index,
            name,
            field,
            reason,
            message,
        }
    }
}

/// What one read accepted and refused; a refused record is absent, never half-imported.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImportOutcome {
    pub accepted: Vec<Snippet>,
    pub refused: Vec<RefusedRecord>,
    pub folders: Vec<String>,
}

impl ImportOutcome {
    pub fn accepted_count(&self) -> usize {
        self.accepted.len()
    }

    pub fn refused_count(&self) -> usize {
        self.refused.len()
    }

    pub fn is_partial(&self) -> bool {
        !self.accepted.is_empty() && !self.refused.is_empty()
    }
}

/// Why a whole library file could not be read or written; it imports nothing.
#[derive(Debug, Error)]
pub enum CodecError {
    #[error("snippet library {path:?} could not be read: {detail}")]
    Read { path: PathBuf, detail: String },
    #[error("snippet library is not valid TOML, so nothing was imported: {detail}")]
    InvalidToml { detail: String },
    #[error(
        "snippet library mixes [[Snippets]] and [[snippets]] container spellings; the pinned \
         snp 1.3.2 fails on such a file silently with exit 0 and an empty listing, so the file \
         is refused here rather than imported as an empty library"
    )]
    MixedContainer,
    #[error("snippet library does not read as snippet records, so nothing was imported: {detail}")]
    InvalidLibrary { detail: String },
    #[error(
        "snippet library {path:?} already exists; export does not replace a file unless the \
         caller confirms the overwrite"
    )]
    OverwriteRefused { path: PathBuf },
    #[error("snippet library {path:?} could not be written: {detail}")]
    Write { path: PathBuf, detail: String },
    #[error("snippet library could not be serialised: {detail}")]
    Serialize { detail: String },
}

pub fn read_library(path: &Path) -> Result<ImportOutcome, CodecError> {
    let text = std::fs::read_to_string(path).map_err(|error| CodecError::Read {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;
    read_library_str(&text)
}

pub fn read_library_str(text: &str) -> Result<ImportOutcome, CodecError> {
    let document: toml::Value = toml::from_str(text).map_err(|error| CodecError::InvalidToml {
        detail: error.to_string(),
    })?;
    if mixes_container_spellings(&document) {
        return Err(CodecError::MixedContainer);
    }
    let library = Snippets::deserialize(document).map_err(|error| CodecError::InvalidLibrary {
        detail: error.to_string(),
    })?;
    Ok(import_records(library))
}

/// Write records as a library snip-it reads, refusing an existing path unless
/// `overwrite` is true.
pub fn write_library(
    path: &Path,
    records: &[Snippet],
    folders: &[String],
    overwrite: bool,
) -> Result<(), CodecError> {
    if !overwrite && path.exists() {
        return Err(CodecError::OverwriteRefused {
            path: path.to_path_buf(),
        });
    }
    let text = write_library_string(records, folders)?;
    std::fs::write(path, text).map_err(|error| CodecError::Write {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })
}

/// Render records as library text. The contract is a semantic round trip: a
/// re-read yields the same record set, never the same bytes.
pub fn write_library_string(records: &[Snippet], folders: &[String]) -> Result<String, CodecError> {
    let library = Snippets {
        snippets: records.to_vec(),
        folders: folders.to_vec(),
    };
    toml::to_string_pretty(&library).map_err(|error| CodecError::Serialize {
        detail: error.to_string(),
    })
}

fn mixes_container_spellings(document: &toml::Value) -> bool {
    document
        .as_table()
        .is_some_and(|table| table.contains_key("snippets") && table.contains_key("Snippets"))
}

fn import_records(library: Snippets) -> ImportOutcome {
    let mut outcome = ImportOutcome {
        accepted: Vec::new(),
        refused: Vec::new(),
        folders: library.folders,
    };
    let mut taken: HashMap<String, usize> = HashMap::new();
    for (offset, record) in library.snippets.into_iter().enumerate() {
        let index = offset + 1;
        if let Some(reason) = refusal_for(&record, &taken) {
            outcome
                .refused
                .push(RefusedRecord::new(index, record_name(&record), reason));
            continue;
        }
        // A refused record's id is not taken: only an accepted record reserves it.
        taken.insert(record.id.clone(), index);
        outcome.accepted.push(record);
    }
    outcome
}

fn refusal_for(record: &Snippet, taken: &HashMap<String, usize>) -> Option<RefusalReason> {
    if record.id.is_empty() {
        return Some(RefusalReason::MissingId);
    }
    if let Some(first_index) = taken.get(&record.id) {
        return Some(RefusalReason::DuplicateId {
            id: record.id.clone(),
            first_index: *first_index,
        });
    }
    if record.command.len() > MAX_COMMAND_BYTES {
        return Some(RefusalReason::CommandTooLong {
            bytes: record.command.len(),
            max_bytes: MAX_COMMAND_BYTES,
        });
    }
    if record.command.contains('\0') {
        return Some(RefusalReason::CommandContainsNul);
    }
    None
}

fn record_name(record: &Snippet) -> String {
    let description = record.description.trim();
    if !description.is_empty() {
        return description.to_string();
    }
    if !record.id.is_empty() {
        return record.id.clone();
    }
    "unnamed record".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SNP_1_3_2_LIBRARY: &str =
        include_str!("../fixtures/snippet_codec/snp-1_3_2-library.toml");
    const MAIN_BRANCH_LIBRARY: &str =
        include_str!("../fixtures/snippet_codec/main-branch-library.toml");
    const MIXED_CONTAINER: &str = include_str!("../fixtures/snippet_codec/mixed-container.toml");
    const OVER_BOUND: &str = include_str!("../fixtures/snippet_codec/over-bound.toml");
    const ALIASES: &str = include_str!("../fixtures/snippet_codec/aliases.toml");
    const CAPITALISED_CONTAINER: &str =
        include_str!("../fixtures/snippet_codec/capitalised-container.toml");

    const PARITY_ID: &str = "parity-record-id";
    const LEGACY_ID: &str =
        "legacy-4f2a9c1d8b7e6a5f4c3d2b1a0f9e8d7c6b5a4f3e2d1c0b9a8f7e6d5c4b3a2f10";

    const FIELD_ID: &str = include_str!("../fixtures/snippet_codec/field-parity/id.toml");
    const FIELD_DESCRIPTION: &str =
        include_str!("../fixtures/snippet_codec/field-parity/description.toml");
    const FIELD_COMMAND: &str = include_str!("../fixtures/snippet_codec/field-parity/command.toml");
    const FIELD_OUTPUT: &str = include_str!("../fixtures/snippet_codec/field-parity/output.toml");
    const FIELD_TAG: &str = include_str!("../fixtures/snippet_codec/field-parity/tag.toml");
    const FIELD_FOLDERS: &str = include_str!("../fixtures/snippet_codec/field-parity/folders.toml");
    const FIELD_FAVORITE: &str =
        include_str!("../fixtures/snippet_codec/field-parity/favorite.toml");
    const FIELD_CREATED_AT: &str =
        include_str!("../fixtures/snippet_codec/field-parity/created_at.toml");
    const FIELD_UPDATED_AT: &str =
        include_str!("../fixtures/snippet_codec/field-parity/updated_at.toml");
    const FIELD_DEVICE_ID: &str =
        include_str!("../fixtures/snippet_codec/field-parity/device_id.toml");
    const FIELD_DELETED: &str = include_str!("../fixtures/snippet_codec/field-parity/deleted.toml");

    #[test]
    fn a_snp_1_3_2_library_imports_with_every_field() {
        let outcome = read_library_str(SNP_1_3_2_LIBRARY).expect("a snp library reads");
        assert_eq!(outcome.refused_count(), 0);
        assert_eq!(outcome.accepted_count(), 2);

        let first = &outcome.accepted[0];
        assert_eq!(first.id, "3f2504e0-4f89-41d3-9a0c-0305e82c3301");
        assert_eq!(first.description, "list listening ports");
        assert_eq!(first.command, "lsof -iTCP -sTCP:LISTEN");
        assert_eq!(first.output, "");
        assert_eq!(first.tags, vec!["network", "ops"]);
        assert!(first.folders.is_empty());
        assert!(!first.favorite);
        assert_eq!(first.created_at, 1_690_000_000);
        assert_eq!(first.updated_at, 1_690_000_100);
        assert_eq!(first.device_id, "");
        assert!(!first.deleted);

        let tombstone = &outcome.accepted[1];
        assert_eq!(tombstone.id, LEGACY_ID);
        assert!(tombstone.deleted);
    }

    #[test]
    fn a_main_branch_library_imports_identically() {
        let snp = read_library_str(SNP_1_3_2_LIBRARY).expect("a snp library reads");
        let main = read_library_str(MAIN_BRANCH_LIBRARY).expect("a main library reads");
        assert_eq!(main.accepted, snp.accepted);
        assert_eq!(main.folders, snp.folders);
        assert_eq!(main.refused_count(), 0);
    }

    #[test]
    fn a_mixed_container_file_is_refused_with_a_sentence() {
        let error = read_library_str(MIXED_CONTAINER).expect_err("a mixed file is refused");
        assert!(matches!(error, CodecError::MixedContainer), "{error}");
        let sentence = error.to_string();
        assert!(sentence.contains("snp 1.3.2"), "{sentence}");
        assert!(sentence.contains("silently"), "{sentence}");
        assert!(sentence.contains("[[Snippets]]"), "{sentence}");
        assert!(sentence.contains("[[snippets]]"), "{sentence}");
    }

    #[test]
    fn invalid_toml_is_refused_with_a_sentence() {
        let error = read_library_str("[[snippets]\nid = \"unterminated\"\n")
            .expect_err("invalid TOML is refused");
        assert!(matches!(error, CodecError::InvalidToml { .. }), "{error}");
        assert!(error.to_string().contains("not valid TOML"), "{error}");
    }

    #[test]
    fn a_duplicate_id_is_refused_with_the_id() {
        const DUPLICATE: &str = "dup-3f2504e0";
        let text = format!(
            "[[snippets]]\nid = \"{DUPLICATE}\"\ndescription = \"first\"\ncommand = \"echo first\"\n\n\
             [[snippets]]\nid = \"{DUPLICATE}\"\ndescription = \"second\"\ncommand = \"echo second\"\n"
        );
        let outcome = read_library_str(&text).expect("a duplicate id is a record refusal");
        assert_eq!(outcome.accepted_count(), 1);
        assert_eq!(outcome.refused_count(), 1);
        let refused = &outcome.refused[0];
        assert_eq!(refused.field, RefusedField::Id);
        assert!(refused.message.contains(DUPLICATE), "{}", refused.message);
        assert_eq!(outcome.accepted[0].description, "first");
    }

    #[test]
    fn an_over_bound_record_is_refused_by_name_while_its_siblings_import() {
        let outcome = read_library_str(OVER_BOUND).expect("the over-bound fixture reads");
        assert_eq!(outcome.accepted_count(), 2);
        assert_eq!(outcome.refused_count(), 1);
        assert!(outcome.is_partial());

        let refused = &outcome.refused[0];
        assert_eq!(refused.name, "huge command record");
        assert_eq!(refused.field, RefusedField::Command);
        assert!(
            matches!(
                refused.reason,
                RefusalReason::CommandTooLong { bytes, max_bytes }
                    if bytes > max_bytes && max_bytes == MAX_COMMAND_BYTES
            ),
            "{:?}",
            refused.reason
        );
        assert!(refused.message.contains("16384"), "{}", refused.message);

        let ids: Vec<&str> = outcome
            .accepted
            .iter()
            .map(|record| record.id.as_str())
            .collect();
        assert_eq!(ids, vec!["sibling-first", "sibling-second"]);
    }

    #[test]
    fn an_unknown_key_is_ignored() {
        let text = "mystery_top_level = 1\n\n[[snippets]]\nid = \"unknown-key\"\n\
                    description = \"has extras\"\ncommand = \"echo hi\"\n\
                    mystery_field = \"ignored\"\n";
        let outcome = read_library_str(text).expect("an unknown key is ignored, not fatal");
        assert_eq!(outcome.refused_count(), 0);
        assert_eq!(outcome.accepted_count(), 1);
        assert_eq!(outcome.accepted[0].command, "echo hi");
    }

    #[test]
    fn a_record_without_an_id_is_refused_rather_than_repaired() {
        let text = "[[snippets]]\ndescription = \"no identity\"\ncommand = \"echo hi\"\n";
        let outcome = read_library_str(text).expect("a missing id is a record refusal");
        assert_eq!(outcome.accepted_count(), 0);
        assert_eq!(outcome.refused_count(), 1);
        assert_eq!(outcome.refused[0].field, RefusedField::Id);
        assert_eq!(outcome.refused[0].name, "no identity");
        assert!(matches!(
            outcome.refused[0].reason,
            RefusalReason::MissingId
        ));
    }

    #[test]
    fn a_command_carrying_a_nul_is_refused() {
        let text = "[[snippets]]\nid = \"nul-command\"\ndescription = \"nul command\"\n\
                    command = \"before\\u0000after\"\n";
        let outcome = read_library_str(text).expect("a NUL is a record refusal");
        assert_eq!(outcome.accepted_count(), 0);
        assert_eq!(outcome.refused_count(), 1);
        assert_eq!(outcome.refused[0].field, RefusedField::Command);
        assert!(matches!(
            outcome.refused[0].reason,
            RefusalReason::CommandContainsNul
        ));
    }

    #[test]
    fn every_field_survives_read_write_read() {
        let plain = || Snippet {
            id: PARITY_ID.to_string(),
            ..Snippet::default()
        };
        let cases: Vec<(&str, &str, Snippet)> = vec![
            (
                "id",
                FIELD_ID,
                Snippet {
                    id: LEGACY_ID.to_string(),
                    ..Snippet::default()
                },
            ),
            (
                "description",
                FIELD_DESCRIPTION,
                Snippet {
                    description: "parity description".to_string(),
                    ..plain()
                },
            ),
            (
                "command",
                FIELD_COMMAND,
                Snippet {
                    command: "echo parity".to_string(),
                    ..plain()
                },
            ),
            (
                "output",
                FIELD_OUTPUT,
                Snippet {
                    output: "captured stdout".to_string(),
                    ..plain()
                },
            ),
            (
                "tag",
                FIELD_TAG,
                Snippet {
                    tags: vec!["alpha".to_string(), "beta".to_string()],
                    ..plain()
                },
            ),
            (
                "folders",
                FIELD_FOLDERS,
                Snippet {
                    folders: vec!["work".to_string()],
                    ..plain()
                },
            ),
            (
                "favorite",
                FIELD_FAVORITE,
                Snippet {
                    favorite: true,
                    ..plain()
                },
            ),
            (
                "created_at",
                FIELD_CREATED_AT,
                Snippet {
                    created_at: 1_700_000_000,
                    ..plain()
                },
            ),
            (
                "updated_at",
                FIELD_UPDATED_AT,
                Snippet {
                    updated_at: 1_700_000_100,
                    ..plain()
                },
            ),
            (
                "device_id",
                FIELD_DEVICE_ID,
                Snippet {
                    device_id: "device-parity".to_string(),
                    ..plain()
                },
            ),
            (
                "deleted",
                FIELD_DELETED,
                Snippet {
                    deleted: true,
                    ..plain()
                },
            ),
        ];
        assert_eq!(cases.len(), 11, "one fixture per record field");

        for (field, fixture, expected) in cases {
            let imported =
                read_library_str(fixture).unwrap_or_else(|error| panic!("{field}: {error}"));
            assert_eq!(
                imported.accepted,
                vec![expected.clone()],
                "{field} fixture sets only that field"
            );
            let written = write_library_string(&imported.accepted, &imported.folders)
                .unwrap_or_else(|error| panic!("{field}: {error}"));
            let reread =
                read_library_str(&written).unwrap_or_else(|error| panic!("{field}: {error}"));
            assert_eq!(
                reread.accepted,
                vec![expected],
                "{field} survives read -> write -> read"
            );
        }
    }

    #[test]
    fn the_alias_table_loads_every_spelling() {
        let outcome = read_library_str(ALIASES).expect("alias spellings read");
        assert_eq!(outcome.refused_count(), 0);
        assert_eq!(outcome.accepted_count(), 4);

        let capitalised = &outcome.accepted[0];
        assert_eq!(capitalised.id, "alias-capitalised");
        assert_eq!(capitalised.description, "capitalised description");
        assert_eq!(capitalised.command, "echo capitalised");
        assert_eq!(capitalised.tags, vec!["capitalised-tag"]);
        assert_eq!(capitalised.output, "capitalised output");

        let lowercase = &outcome.accepted[1];
        assert_eq!(lowercase.id, "alias-upper-id");
        assert_eq!(lowercase.description, "name alias");
        assert_eq!(lowercase.command, "echo name");
        assert_eq!(lowercase.tags, vec!["one", "two"]);
        assert_eq!(lowercase.output, "lowercase output");

        let singular = &outcome.accepted[2];
        assert_eq!(singular.id, "alias-singular-id");
        assert_eq!(singular.tags, vec!["singular"]);
        let plural = &outcome.accepted[3];
        assert_eq!(plural.tags, vec!["upper"]);
        assert_eq!(plural.command, "echo upper");
        assert_eq!(plural.id, "alias-upper-only");

        let capitalised_container =
            read_library_str(CAPITALISED_CONTAINER).expect("the capitalised container reads");
        assert_eq!(capitalised_container.accepted_count(), 1);
        assert_eq!(
            capitalised_container.accepted[0].description,
            "capitalised container"
        );
        assert_eq!(capitalised_container.accepted[0].command, "echo container");
    }

    #[test]
    fn an_export_reimports_to_the_same_record_set() {
        let records = vec![
            Snippet {
                id: "3f2504e0-4f89-41d3-9a0c-0305e82c3301".to_string(),
                description: "uuid identity".to_string(),
                command: "echo one".to_string(),
                ..Snippet::default()
            },
            Snippet {
                id: LEGACY_ID.to_string(),
                description: "legacy identity".to_string(),
                command: "echo two <name=default>".to_string(),
                output: "a local note".to_string(),
                tags: vec!["alpha".to_string(), "beta".to_string()],
                folders: vec!["ops".to_string()],
                favorite: true,
                created_at: 1_700_000_000,
                updated_at: 1_700_000_100,
                device_id: "device-alpha".to_string(),
                deleted: false,
            },
            Snippet {
                id: "tombstone-id".to_string(),
                description: "deleted record".to_string(),
                command: "echo three".to_string(),
                deleted: true,
                ..Snippet::default()
            },
        ];
        let folders = vec!["ops".to_string()];
        let written = write_library_string(&records, &folders).expect("export serialises");
        assert!(written.contains("[[snippets]]"), "{written}");
        assert!(!written.contains("[[Snippets]]"), "{written}");

        let reimported = read_library_str(&written).expect("the export re-imports");
        assert_eq!(reimported.refused_count(), 0);
        assert_eq!(reimported.accepted, records);
        assert_eq!(reimported.folders, folders);
    }

    #[test]
    fn an_export_refuses_to_replace_a_file_without_confirmation() {
        let directory = tempfile::tempdir().expect("a temporary directory");
        let path = directory.path().join("library.toml");
        std::fs::write(&path, "existing").expect("seed an existing file");
        let records = vec![Snippet {
            id: "export-id".to_string(),
            description: "exported".to_string(),
            command: "echo exported".to_string(),
            ..Snippet::default()
        }];

        let error =
            write_library(&path, &records, &[], false).expect_err("the file is not replaced");
        assert!(
            matches!(error, CodecError::OverwriteRefused { .. }),
            "{error}"
        );
        assert!(
            error.to_string().contains("library.toml"),
            "the refusal names the path: {error}"
        );
        assert_eq!(
            std::fs::read_to_string(&path).expect("the seeded file is intact"),
            "existing"
        );

        write_library(&path, &records, &[], true).expect("a confirmed overwrite writes");
        let reread = read_library(&path).expect("the written file reads");
        assert_eq!(reread.accepted, records);
    }
}
