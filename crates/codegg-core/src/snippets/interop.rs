//! Import and export a snip-it library against the daemon-owned store.
//!
//! An import reads the whole file before it writes, so a file-level refusal
//! commits nothing; each accepted record then lands in its own transaction, so
//! a refused record is absent rather than half-written and its siblings stay.
//! An export is judged by re-importing to the same record set, never by byte
//! identity, and it refuses a target inside a checkout.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use thiserror::Error;

use super::{ImportWriteError, ImportedRecord, Snippet, SnippetError, SnippetImport, SnippetStore};
use crate::checkout_reservation::{canonical_identity_absolute, canonicalize_existing_prefix};
use crate::snippet_codec::{self, CodecError, RefusedField};

/// The most refusal lines one report carries; the counts are never truncated.
pub const MAX_REPORTED_REFUSALS: usize = 16;

/// The field a report says refused a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportField {
    Id,
    Command,
    Store,
}

impl ReportField {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Id => "id",
            Self::Command => "command",
            Self::Store => "store",
        }
    }
}

impl From<RefusedField> for ReportField {
    fn from(field: RefusedField) -> Self {
        match field {
            RefusedField::Id => Self::Id,
            RefusedField::Command => Self::Command,
        }
    }
}

/// One record an import refused, named with the field that refused it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedSnippet {
    pub name: String,
    pub field: ReportField,
    pub message: String,
}

/// What one import did. `refused_total` counts every refusal; `refusals`
/// carries at most [`MAX_REPORTED_REFUSALS`] of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportReport {
    pub path: PathBuf,
    pub imported: usize,
    pub skipped: usize,
    pub refused_total: usize,
    pub refusals: Vec<RefusedSnippet>,
    pub omitted_refusals: usize,
}

impl ImportReport {
    /// The one-line report a caller prints.
    pub fn summary(&self) -> String {
        let mut summary = format!(
            "imported {}, skipped {}, refused {}",
            self.imported, self.skipped, self.refused_total
        );
        if self.omitted_refusals > 0 {
            summary.push_str(&format!(
                "; {} more refused records not listed",
                self.omitted_refusals
            ));
        }
        summary
    }

    fn refuse(&mut self, name: String, field: ReportField, message: String) {
        self.refused_total += 1;
        if self.refusals.len() < MAX_REPORTED_REFUSALS {
            self.refusals.push(RefusedSnippet {
                name,
                field,
                message,
            });
        } else {
            self.omitted_refusals += 1;
        }
    }
}

/// What one export wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportReport {
    pub path: PathBuf,
    pub records: usize,
    pub folders: usize,
}

/// Why an import or an export did nothing at the file level.
#[derive(Debug, Error)]
pub enum InteropError {
    #[error("a snippet import or export needs a file path; no default library is read")]
    MissingPath,
    #[error(
        "snippet library path {0:?} is relative; the daemon never resolves a library path against its own working directory"
    )]
    RelativePath(PathBuf),
    #[error(
        "snippet export path {path:?} resolves inside checkout {root:?}; a snippet export writes a corpus file outside every checkout"
    )]
    InsideCheckout { path: PathBuf, root: PathBuf },
    #[error("{0}")]
    Codec(#[from] CodecError),
    #[error("{0}")]
    Store(#[from] SnippetError),
}

/// Read one library file and write the records it carries.
pub async fn import_library(
    store: &SnippetStore,
    path: &Path,
    origin_library: &str,
) -> Result<ImportReport, InteropError> {
    let target = resolve_target(path)?;
    let outcome = snippet_codec::read_library(&target)?;
    let mut report = ImportReport {
        path: target,
        imported: 0,
        skipped: 0,
        refused_total: 0,
        refusals: Vec::new(),
        omitted_refusals: 0,
    };
    for refused in outcome.refused {
        report.refuse(refused.name, refused.field.into(), refused.message);
    }
    for record in outcome.accepted {
        let name = record_name(&record);
        match store.import_record(to_store_record(record, origin_library)).await {
            Ok(ImportedRecord::Inserted(_)) => report.imported += 1,
            Ok(ImportedRecord::Skipped(_)) => report.skipped += 1,
            Err(ImportWriteError::Conflict { id }) => report.refuse(
                name,
                ReportField::Id,
                format!("id {id:?} already exists here with a different body; the import does not overwrite it"),
            ),
            Err(ImportWriteError::Tombstone { id }) => report.refuse(
                name,
                ReportField::Id,
                format!("id {id:?} is already deleted here; the import does not resurrect it"),
            ),
            Err(ImportWriteError::Capacity(error)) => {
                report.refuse(name, ReportField::Store, error.to_string())
            }
            Err(ImportWriteError::Store(error)) => return Err(InteropError::Store(error)),
        }
    }
    Ok(report)
}

/// Write every stored record, tombstones included, as one library file.
pub async fn export_library(
    store: &SnippetStore,
    path: &Path,
    overwrite: bool,
    checkout_roots: &[PathBuf],
) -> Result<ExportReport, InteropError> {
    let target = resolve_target(path)?;
    refuse_inside_checkout(&target, checkout_roots)?;
    let stored = store.list_all().await?;
    let folders = library_folders(&stored);
    let records: Vec<snip_format::Snippet> = stored.into_iter().map(to_codec_record).collect();
    snippet_codec::write_library(&target, &records, &folders, overwrite)?;
    Ok(ExportReport {
        path: target,
        records: records.len(),
        folders: folders.len(),
    })
}

fn resolve_target(path: &Path) -> Result<PathBuf, InteropError> {
    if path.as_os_str().is_empty() {
        return Err(InteropError::MissingPath);
    }
    canonical_identity_absolute(path).map_err(|_| InteropError::RelativePath(path.to_path_buf()))
}

fn refuse_inside_checkout(target: &Path, checkout_roots: &[PathBuf]) -> Result<(), InteropError> {
    for root in checkout_roots {
        let root = canonicalize_existing_prefix(root);
        if target == root.as_path() || target.starts_with(&root) {
            return Err(InteropError::InsideCheckout {
                path: target.to_path_buf(),
                root,
            });
        }
    }
    Ok(())
}

fn library_folders(records: &[Snippet]) -> Vec<String> {
    let mut folders = BTreeSet::new();
    for record in records {
        for folder in &record.folders {
            folders.insert(folder.clone());
        }
    }
    folders.into_iter().collect()
}

fn to_store_record(record: snip_format::Snippet, origin_library: &str) -> SnippetImport {
    SnippetImport {
        id: record.id,
        description: record.description,
        command: record.command,
        tag: record.tags,
        output: record.output,
        folders: record.folders,
        favorite: record.favorite,
        created_at: record.created_at,
        updated_at: record.updated_at,
        device_id: record.device_id,
        deleted: record.deleted,
        origin_library: origin_library.to_string(),
    }
}

fn to_codec_record(record: Snippet) -> snip_format::Snippet {
    snip_format::Snippet {
        id: record.id,
        description: record.description,
        command: record.command,
        tags: record.tag,
        output: record.output,
        folders: record.folders,
        favorite: record.favorite,
        created_at: record.created_at,
        updated_at: record.updated_at,
        device_id: record.device_id,
        deleted: record.deleted,
    }
}

fn record_name(record: &snip_format::Snippet) -> String {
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
    use crate::snippet_codec::{self, CodecError};
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use std::str::FromStr;
    use uuid::Uuid;

    const SNP_LIBRARY: &str =
        include_str!("../../../../tests/fixtures/snippet/snp-1-3-2-library.toml");
    const MAIN_LIBRARY: &str =
        include_str!("../../../../tests/fixtures/snippet/main-branch-library.toml");
    const MIXED_CONTAINER: &str =
        include_str!("../../../../tests/fixtures/snippet/mixed-container.toml");
    const OVER_BOUND: &str = include_str!("../../../../tests/fixtures/snippet/over-bound.toml");
    const ALIASES: &str = include_str!("../../fixtures/snippet_codec/aliases.toml");

    async fn empty_store() -> SnippetStore {
        let name = format!("snippets_interop_{}", Uuid::new_v4().simple());
        let options =
            SqliteConnectOptions::from_str(&format!("file:{name}?mode=memory&cache=shared"))
                .expect("valid in-memory sqlite options")
                .create_if_missing(true)
                .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .expect("connect isolated snippets database");
        crate::session::schema::migrate(&pool)
            .await
            .expect("migrations run inside the isolated pool helper");
        SnippetStore::new(pool)
    }

    fn library_file(parent: &Path, name: &str, text: &str) -> PathBuf {
        let path = parent.join(name);
        std::fs::write(&path, text).expect("seed a library file");
        path
    }

    #[tokio::test(flavor = "current_thread")]
    async fn every_record_field_survives_a_store_import_and_export() {
        let cases: [(&str, &str); 11] = [
            (
                "id",
                include_str!("../../fixtures/snippet_codec/field-parity/id.toml"),
            ),
            (
                "description",
                include_str!("../../fixtures/snippet_codec/field-parity/description.toml"),
            ),
            (
                "command",
                include_str!("../../fixtures/snippet_codec/field-parity/command.toml"),
            ),
            (
                "output",
                include_str!("../../fixtures/snippet_codec/field-parity/output.toml"),
            ),
            (
                "tag",
                include_str!("../../fixtures/snippet_codec/field-parity/tag.toml"),
            ),
            (
                "folders",
                include_str!("../../fixtures/snippet_codec/field-parity/folders.toml"),
            ),
            (
                "favorite",
                include_str!("../../fixtures/snippet_codec/field-parity/favorite.toml"),
            ),
            (
                "created_at",
                include_str!("../../fixtures/snippet_codec/field-parity/created_at.toml"),
            ),
            (
                "updated_at",
                include_str!("../../fixtures/snippet_codec/field-parity/updated_at.toml"),
            ),
            (
                "device_id",
                include_str!("../../fixtures/snippet_codec/field-parity/device_id.toml"),
            ),
            (
                "deleted",
                include_str!("../../fixtures/snippet_codec/field-parity/deleted.toml"),
            ),
        ];
        for (field, text) in cases {
            let store = empty_store().await;
            let directory = tempfile::tempdir().expect("a temporary directory");
            let path = library_file(directory.path(), "parity.toml", text);
            let expected = snippet_codec::read_library_str(text)
                .unwrap_or_else(|error| panic!("{field}: {error}"))
                .accepted;
            let report = import_library(&store, &path, "parity")
                .await
                .unwrap_or_else(|error| panic!("{field}: {error}"));
            assert_eq!(report.imported, 1, "{field} imports one record");
            let stored = store.list_all().await.expect("list imported records");
            let round_tripped: Vec<snip_format::Snippet> =
                stored.into_iter().map(to_codec_record).collect();
            assert_eq!(round_tripped, expected, "{field} survives the store write");

            let export_path = directory.path().join("parity-export.toml");
            export_library(&store, &export_path, false, &[])
                .await
                .unwrap_or_else(|error| panic!("{field}: {error}"));
            let reread = snippet_codec::read_library(&export_path)
                .unwrap_or_else(|error| panic!("{field}: {error}"));
            assert_eq!(
                reread.accepted, expected,
                "{field} survives read -> write -> read"
            );
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_alias_table_reaches_the_store() {
        let store = empty_store().await;
        let directory = tempfile::tempdir().expect("a temporary directory");
        let path = library_file(directory.path(), "aliases.toml", ALIASES);
        let report = import_library(&store, &path, "aliases")
            .await
            .expect("every alias spelling imports");
        assert_eq!(report.imported, 4);
        assert_eq!(report.refused_total, 0);

        let stored = store.list_all().await.expect("list aliased records");
        let by_id = |id: &str| {
            stored
                .iter()
                .find(|record| record.id == id)
                .unwrap_or_else(|| panic!("{id} imported"))
        };
        assert_eq!(
            by_id("alias-capitalised").description,
            "capitalised description"
        );
        assert_eq!(by_id("alias-capitalised").command, "echo capitalised");
        assert_eq!(by_id("alias-capitalised").tag, ["capitalised-tag"]);
        assert_eq!(by_id("alias-capitalised").output, "capitalised output");
        assert_eq!(by_id("alias-upper-id").description, "name alias");
        assert_eq!(by_id("alias-upper-id").command, "echo name");
        assert_eq!(by_id("alias-upper-id").tag, ["one", "two"]);
        assert_eq!(by_id("alias-upper-id").output, "lowercase output");
        assert_eq!(by_id("alias-singular-id").tag, ["singular"]);
        assert_eq!(by_id("alias-upper-only").tag, ["upper"]);
        assert_eq!(by_id("alias-upper-only").command, "echo upper");
    }

    #[test]
    fn a_main_branch_library_stores_the_same_records_as_a_snp_library() {
        let snp = snippet_codec::read_library_str(SNP_LIBRARY).expect("a snp library reads");
        let main = snippet_codec::read_library_str(MAIN_LIBRARY).expect("a main library reads");
        let snp_rows: Vec<SnippetImport> = snp
            .accepted
            .into_iter()
            .map(|record| to_store_record(record, "snp"))
            .collect();
        let main_rows: Vec<SnippetImport> = main
            .accepted
            .into_iter()
            .map(|record| to_store_record(record, "snp"))
            .collect();
        assert_eq!(main_rows, snp_rows);
        assert_eq!(snp_rows.len(), 2);
        assert!(snp_rows.iter().any(|row| row.deleted));
        assert!(
            snp_rows.iter().any(|row| row.id.starts_with("legacy-")),
            "a legacy digest is carried verbatim"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_mixed_container_file_is_refused_and_commits_nothing() {
        let store = empty_store().await;
        let directory = tempfile::tempdir().expect("a temporary directory");
        let path = library_file(directory.path(), "mixed.toml", MIXED_CONTAINER);
        let error = import_library(&store, &path, "mixed")
            .await
            .expect_err("a mixed container file is refused");
        let sentence = error.to_string();
        assert!(
            matches!(error, InteropError::Codec(CodecError::MixedContainer)),
            "{sentence}"
        );
        assert!(sentence.contains("[[Snippets]]"), "{sentence}");
        assert!(sentence.contains("[[snippets]]"), "{sentence}");
        assert!(
            sentence.contains("snp 1.3.2") && sentence.contains("silently"),
            "the refusal names the behaviour it diverges from: {sentence}"
        );
        assert!(store
            .list_all()
            .await
            .expect("list after a file refusal")
            .is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_duplicate_id_is_refused_with_the_id_while_its_siblings_import() {
        const DUPLICATE: &str = "dup-3f2504e0";
        let text = format!(
            "[[snippets]]\nid = \"{DUPLICATE}\"\ndescription = \"first\"\ncommand = \"echo first\"\n\n\
             [[snippets]]\nid = \"{DUPLICATE}\"\ndescription = \"second\"\ncommand = \"echo second\"\n"
        );
        let store = empty_store().await;
        let directory = tempfile::tempdir().expect("a temporary directory");
        let path = library_file(directory.path(), "duplicate.toml", &text);
        let report = import_library(&store, &path, "duplicate")
            .await
            .expect("a duplicate id is a record refusal, not a file refusal");
        assert_eq!(report.imported, 1);
        assert_eq!(report.refused_total, 1);
        assert_eq!(report.refusals[0].field, ReportField::Id);
        assert!(
            report.refusals[0].message.contains(DUPLICATE),
            "{}",
            report.refusals[0].message
        );
        assert_eq!(store.list_all().await.expect("list").len(), 1);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_over_bound_record_is_refused_by_name_while_its_siblings_import() {
        let store = empty_store().await;
        let directory = tempfile::tempdir().expect("a temporary directory");
        let path = library_file(directory.path(), "over-bound.toml", OVER_BOUND);
        let report = import_library(&store, &path, "over-bound")
            .await
            .expect("the file reads");
        assert_eq!(report.imported, 2);
        assert_eq!(report.refused_total, 1);
        assert_eq!(report.refusals[0].name, "huge command record");
        assert_eq!(report.refusals[0].field, ReportField::Command);
        assert!(
            report.refusals[0].message.contains("16384"),
            "{}",
            report.refusals[0].message
        );
        let ids: Vec<String> = store
            .list_all()
            .await
            .expect("list")
            .into_iter()
            .map(|record| record.id)
            .collect();
        assert_eq!(ids, ["sibling-first", "sibling-second"]);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_long_description_is_stored_verbatim_and_never_refused() {
        let long = "l".repeat(300);
        let text = format!(
            "[[snippets]]\nid = \"long-description\"\ndescription = \"{long}\"\ncommand = \"echo long\"\n"
        );
        let store = empty_store().await;
        let directory = tempfile::tempdir().expect("a temporary directory");
        let path = library_file(directory.path(), "long.toml", &text);
        let report = import_library(&store, &path, "long")
            .await
            .expect("a long label imports");
        assert_eq!(report.imported, 1);
        assert_eq!(report.refused_total, 0);
        let stored = store.list_all().await.expect("list");
        assert_eq!(stored[0].description, long);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_unknown_key_is_ignored_by_the_store_import() {
        let text = "mystery_top_level = 1\n\n[[snippets]]\nid = \"unknown-key\"\n\
                    description = \"has extras\"\ncommand = \"echo hi\"\n\
                    mystery_field = \"ignored\"\n";
        let store = empty_store().await;
        let directory = tempfile::tempdir().expect("a temporary directory");
        let path = library_file(directory.path(), "unknown.toml", text);
        let report = import_library(&store, &path, "unknown")
            .await
            .expect("an unknown key is ignored, not fatal");
        assert_eq!(report.imported, 1);
        assert_eq!(report.refused_total, 0);
        let stored = store.list_all().await.expect("list");
        assert_eq!(stored[0].command, "echo hi");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_export_reimports_to_the_same_record_set() {
        let first = empty_store().await;
        let directory = tempfile::tempdir().expect("a temporary directory");
        let path = library_file(directory.path(), "source.toml", SNP_LIBRARY);
        import_library(&first, &path, "snp")
            .await
            .expect("the snp library imports");
        let before = first.list_all().await.expect("list before the export");
        assert_eq!(before.len(), 2);
        assert_eq!(first.list().await.expect("list live records").len(), 1);

        let export_path = directory.path().join("export.toml");
        let report = export_library(&first, &export_path, false, &[])
            .await
            .expect("the export writes");
        assert_eq!(report.records, 2);

        let second = empty_store().await;
        let reimport = import_library(&second, &export_path, "snp")
            .await
            .expect("the export re-imports");
        assert_eq!(reimport.imported, 2);
        assert_eq!(reimport.refused_total, 0);
        let after = second.list_all().await.expect("list after the re-import");
        assert_eq!(after, before, "the exported record set is identical");
        assert!(after.iter().any(|record| record.deleted));
        assert!(after.iter().any(|record| record.id.starts_with("legacy-")));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_export_refuses_an_existing_file_until_the_path_is_confirmed() {
        let store = empty_store().await;
        let directory = tempfile::tempdir().expect("a temporary directory");
        let path = library_file(directory.path(), "source.toml", SNP_LIBRARY);
        import_library(&store, &path, "snp")
            .await
            .expect("the library imports");
        let export_path = library_file(directory.path(), "export.toml", "existing");
        let error = export_library(&store, &export_path, false, &[])
            .await
            .expect_err("an existing file is not replaced");
        assert!(
            matches!(
                error,
                InteropError::Codec(CodecError::OverwriteRefused { .. })
            ),
            "{error}"
        );
        assert_eq!(
            std::fs::read_to_string(&export_path).expect("the seeded file is intact"),
            "existing"
        );
        export_library(&store, &export_path, true, &[])
            .await
            .expect("a confirmed overwrite writes");
        assert_eq!(
            snippet_codec::read_library(&export_path)
                .expect("the export reads")
                .accepted_count(),
            2
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_export_refuses_a_target_inside_a_checkout() {
        let store = empty_store().await;
        let directory = tempfile::tempdir().expect("a temporary directory");
        let path = library_file(directory.path(), "source.toml", SNP_LIBRARY);
        import_library(&store, &path, "snp")
            .await
            .expect("the library imports");
        let checkout = tempfile::tempdir().expect("a temporary checkout");
        std::fs::write(checkout.path().join("README.md"), "checkout").expect("seed the checkout");
        let target = checkout.path().join("nested").join("library.toml");
        let roots = [checkout.path().to_path_buf()];
        let error = export_library(&store, &target, false, &roots)
            .await
            .expect_err("a target inside a checkout is refused");
        let sentence = error.to_string();
        assert!(
            matches!(error, InteropError::InsideCheckout { .. }),
            "{sentence}"
        );
        assert!(sentence.contains("inside checkout"), "{sentence}");
        assert!(sentence.contains("library.toml"), "{sentence}");
        assert!(!target.exists(), "the refused path was never written");
        assert!(!checkout.path().join("nested").exists());

        let outside = tempfile::tempdir().expect("a directory outside every checkout");
        export_library(&store, &outside.path().join("library.toml"), false, &roots)
            .await
            .expect("an export outside every checkout writes");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_partial_import_reports_both_outcomes() {
        let store = empty_store().await;
        let directory = tempfile::tempdir().expect("a temporary directory");
        let path = library_file(directory.path(), "over-bound.toml", OVER_BOUND);
        let report = import_library(&store, &path, "over-bound")
            .await
            .expect("the file reads");
        assert_eq!(report.imported, 2);
        assert_eq!(report.refused_total, 1);
        assert_eq!(report.omitted_refusals, 0);
        assert_eq!(report.summary(), "imported 2, skipped 0, refused 1");
        assert!(
            report.refusals[0].message.contains("huge command record"),
            "{}",
            report.refusals[0].message
        );
        assert_eq!(store.list_all().await.expect("list").len(), 2);
    }

    #[test]
    fn a_report_is_bounded_and_counts_what_it_omits() {
        let mut report = ImportReport {
            path: PathBuf::from("/tmp/library.toml"),
            imported: 0,
            skipped: 0,
            refused_total: 0,
            refusals: Vec::new(),
            omitted_refusals: 0,
        };
        for index in 0..(MAX_REPORTED_REFUSALS + 3) {
            report.refuse(
                format!("record-{index}"),
                ReportField::Command,
                "over the bound".to_string(),
            );
        }
        assert_eq!(report.refused_total, MAX_REPORTED_REFUSALS + 3);
        assert_eq!(report.refusals.len(), MAX_REPORTED_REFUSALS);
        assert_eq!(report.omitted_refusals, 3);
        assert!(report
            .summary()
            .ends_with("; 3 more refused records not listed"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_failed_read_commits_nothing() {
        let store = empty_store().await;
        let directory = tempfile::tempdir().expect("a temporary directory");
        let missing = directory.path().join("absent.toml");
        let error = import_library(&store, &missing, "absent")
            .await
            .expect_err("a missing file is refused");
        assert!(
            matches!(error, InteropError::Codec(CodecError::Read { .. })),
            "{error}"
        );
        assert!(error.to_string().contains("absent.toml"), "{error}");
        assert!(store
            .list_all()
            .await
            .expect("list after a failed read")
            .is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_repeated_import_skips_identically_and_refuses_a_changed_body() {
        let store = empty_store().await;
        let directory = tempfile::tempdir().expect("a temporary directory");
        let path = library_file(directory.path(), "source.toml", SNP_LIBRARY);
        import_library(&store, &path, "snp")
            .await
            .expect("the first import writes");
        let repeat = import_library(&store, &path, "snp")
            .await
            .expect("a repeated import is not an error");
        assert_eq!(repeat.imported, 0);
        assert_eq!(repeat.skipped, 2);
        assert_eq!(repeat.refused_total, 0);

        let changed = SNP_LIBRARY.replace("lsof -iTCP -sTCP:LISTEN", "lsof -i");
        let changed_path = library_file(directory.path(), "changed.toml", &changed);
        let report = import_library(&store, &changed_path, "snp")
            .await
            .expect("a changed body is a record refusal");
        assert_eq!(report.imported, 0);
        assert_eq!(report.skipped, 1);
        assert_eq!(report.refused_total, 1);
        assert_eq!(report.refusals[0].field, ReportField::Id);
        assert!(
            report.refusals[0]
                .message
                .contains("3f2504e0-4f89-41d3-9a0c-0305e82c3301"),
            "{}",
            report.refusals[0].message
        );
        let stored = store.list_all().await.expect("list after the refusal");
        let live = stored
            .iter()
            .find(|record| record.id == "3f2504e0-4f89-41d3-9a0c-0305e82c3301")
            .expect("the original record stays");
        assert_eq!(live.command, "lsof -iTCP -sTCP:LISTEN");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_missing_or_relative_path_refuses_with_a_sentence() {
        let store = empty_store().await;
        let missing = import_library(&store, Path::new(""), "none")
            .await
            .expect_err("an empty path is refused");
        assert!(matches!(missing, InteropError::MissingPath), "{missing}");
        assert!(
            missing.to_string().contains("needs a file path"),
            "{missing}"
        );

        let export_missing = export_library(&store, Path::new(""), false, &[])
            .await
            .expect_err("an empty export path is refused");
        assert!(
            matches!(export_missing, InteropError::MissingPath),
            "{export_missing}"
        );

        let relative = import_library(&store, Path::new("snippets.toml"), "none")
            .await
            .expect_err("a relative path is refused");
        assert!(
            matches!(relative, InteropError::RelativePath(_)),
            "{relative}"
        );
        assert!(
            relative
                .to_string()
                .contains("never resolves a library path against its own working directory"),
            "{relative}"
        );
        assert!(store
            .list_all()
            .await
            .expect("list after path refusals")
            .is_empty());
    }

    #[test]
    fn no_snippet_path_spawns_a_process() {
        let needles = [
            ["std::", "process"].concat(),
            ["tokio::", "process"].concat(),
            ["Command", "::new"].concat(),
        ];
        for source in [
            include_str!("mod.rs"),
            include_str!("interop.rs"),
            include_str!("../snippet_codec.rs"),
        ] {
            for needle in &needles {
                assert!(
                    !source.contains(needle.as_str()),
                    "a snippet path holds no process spawn: {needle}"
                );
            }
        }
    }
}
