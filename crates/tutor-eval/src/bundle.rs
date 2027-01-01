//! Per-objective Hugging Face export bundles: split files, manifest, card, and checksums.
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::definition::Objective;
use crate::{Error, invalid, sha256_file, sha256_hex};

/// Required headings in every generated `CARD.md`.
pub const CARD_SECTIONS: &[&str] = &[
    "## Coverage",
    "## Provenance",
    "## Permitted uses",
    "## Verification",
    "## Limits",
    "## Split counts",
    "## SHA-256 hashes",
];

/// Caller-supplied dataset-card metadata. Coverage, provenance, permitted uses,
/// verification, and limits are never inferred from the manifest.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardMetadata {
    /// Covered topics/families for this release.
    pub coverage: Vec<String>,
    /// Data sources and generation provenance statement.
    pub provenance: String,
    /// Permitted uses/license statement.
    pub permitted_uses: String,
    /// Verification method statement.
    pub verification: String,
    /// Known limits and exclusions.
    pub limits: Vec<String>,
}

/// SHA-256 and byte length of one bundle file.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileDigest {
    /// Hex SHA-256.
    pub sha256: String,
    /// Byte length.
    pub bytes: u64,
}

/// `release.json`: the bundle's objective-scoped identity and artifact digests.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseInfo {
    /// Bundle format version (currently 1).
    pub schema_version: u32,
    /// Dataset family.
    pub family: String,
    /// Objective this bundle is for.
    pub objective: Objective,
    /// Release version, matching the assembly manifest.
    pub version: String,
    /// SHA-256 of the assembly `manifest.json`.
    pub source_manifest_sha256: String,
    /// Accepted rows per split.
    pub split_counts: BTreeMap<String, usize>,
    /// Every bundle file (except `checksums.sha256`) with digest and length.
    pub files: BTreeMap<String, FileDigest>,
    /// Card metadata recorded with the bundle.
    pub card: CardMetadata,
}

/// A bundle whose files, manifest, card, and checksums have been verified.
#[derive(Debug, Clone)]
pub struct VerifiedBundle {
    /// Parsed `release.json`.
    pub release: ReleaseInfo,
    /// All accepted row IDs present in the split files.
    pub row_ids: HashSet<String>,
    /// Number of files verified against `checksums.sha256`.
    pub files_checked: usize,
    /// Total accepted rows across splits.
    pub rows: usize,
}

/// Build an immutable per-objective Hugging Face export bundle from a
/// `tutor-build` output directory.
///
/// # Errors
/// Fails when the source manifest is missing/inconsistent, the output
/// directory already exists, or card metadata is empty.
pub fn build_bundle(
    source: &Path,
    family: &str,
    objective: Objective,
    version: &str,
    card: &CardMetadata,
    out: &Path,
) -> Result<ReleaseInfo, Error> {
    if family.trim().is_empty() || version.trim().is_empty() {
        return Err(invalid("bundle_identity: family and version are required"));
    }
    validate_card_metadata(card)?;
    if out.exists() {
        return Err(invalid(format!(
            "bundle_exists: {} already exists; released artifacts are immutable",
            out.display()
        )));
    }
    let manifest_bytes =
        std::fs::read(source.join("manifest.json")).map_err(|source_error| Error::Io {
            path: source.join("manifest.json"),
            source: source_error,
        })?;
    let manifest_sha = sha256_hex(&manifest_bytes);
    let sidecar =
        std::fs::read_to_string(source.join("manifest.json.sha256")).map_err(|source_error| {
            Error::Io {
                path: source.join("manifest.json.sha256"),
                source: source_error,
            }
        })?;
    if sidecar.trim() != manifest_sha {
        return Err(invalid(
            "bundle_manifest_hash: manifest.json.sha256 does not match manifest.json",
        ));
    }
    let manifest: serde_json::Value =
        serde_json::from_slice(&manifest_bytes).map_err(|source_error| Error::Json {
            path: source.join("manifest.json"),
            source: source_error,
        })?;
    if manifest.get("family").and_then(|v| v.as_str()) != Some(family) {
        return Err(invalid(
            "bundle_manifest_mismatch: manifest family does not match bundle family",
        ));
    }
    if manifest.get("release").and_then(|v| v.as_str()) != Some(version) {
        return Err(invalid(
            "bundle_manifest_mismatch: manifest release does not match bundle version",
        ));
    }
    let split_counts_value = manifest
        .get("counts")
        .and_then(|c| c.get("splits"))
        .and_then(|s| s.as_object())
        .ok_or_else(|| invalid("bundle_manifest: counts.splits missing"))?;
    let mut split_counts = BTreeMap::new();
    let mut rows_per_split = Vec::new();
    for (split, count) in split_counts_value {
        let expected = count
            .as_u64()
            .ok_or_else(|| invalid("bundle_manifest: non-integer split count"))?
            as usize;
        if split.contains('/') || split.contains("..") {
            return Err(invalid("bundle_manifest: invalid split name"));
        }
        split_counts.insert(split.clone(), expected);
        rows_per_split.push((split.clone(), expected));
    }
    if split_counts.is_empty() {
        return Err(invalid("bundle_manifest: no splits to export"));
    }
    if !split_counts.contains_key("train") {
        return Err(invalid("bundle_manifest: train split is required"));
    }
    let parent = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).map_err(|source_error| Error::Io {
        path: parent.to_owned(),
        source: source_error,
    })?;
    let staged = tempfile::Builder::new()
        .prefix(".tutor-eval-bundle-")
        .tempdir_in(parent)
        .map_err(|source_error| Error::Io {
            path: parent.to_owned(),
            source: source_error,
        })?;
    let stage = staged.path();
    let mut files = BTreeMap::new();
    for (split, expected_rows) in &rows_per_split {
        let name = format!("{split}.jsonl");
        let src = source.join(&name);
        let bytes = std::fs::read(&src).map_err(|source_error| Error::Io {
            path: src.clone(),
            source: source_error,
        })?;
        let digest = sha256_hex(&bytes);
        let meta = manifest
            .get("artifacts")
            .and_then(|a| a.get(&name))
            .ok_or_else(|| {
                invalid(format!(
                    "bundle_manifest: missing artifact digest for {name}"
                ))
            })?;
        if meta.get("sha256").and_then(|v| v.as_str()) != Some(digest.as_str())
            || meta.get("bytes").and_then(|v| v.as_u64()) != Some(bytes.len() as u64)
        {
            return Err(invalid(format!(
                "bundle_manifest: {name} does not match manifest digest"
            )));
        }
        let row_count = bytes
            .split(|b| *b == b'\n')
            .filter(|line| !line.iter().all(u8::is_ascii_whitespace))
            .count();
        if row_count != *expected_rows {
            return Err(invalid(format!(
                "bundle_manifest: {name} has {row_count} rows, manifest says {expected_rows}"
            )));
        }
        std::fs::write(stage.join(&name), &bytes).map_err(|source_error| Error::Io {
            path: stage.join(&name),
            source: source_error,
        })?;
        files.insert(
            name,
            FileDigest {
                sha256: digest,
                bytes: bytes.len() as u64,
            },
        );
    }
    for (name, bytes) in [
        ("manifest.json".to_owned(), manifest_bytes.as_slice()),
        ("manifest.json.sha256".to_owned(), sidecar.as_bytes()),
    ] {
        std::fs::write(stage.join(&name), bytes).map_err(|source_error| Error::Io {
            path: stage.join(&name),
            source: source_error,
        })?;
        files.insert(
            name,
            FileDigest {
                sha256: sha256_hex(bytes),
                bytes: bytes.len() as u64,
            },
        );
    }
    let release = ReleaseInfo {
        schema_version: 1,
        family: family.to_owned(),
        objective,
        version: version.to_owned(),
        source_manifest_sha256: manifest_sha,
        split_counts: split_counts.clone(),
        files: files.clone(),
        card: card.clone(),
    };
    let release_bytes =
        serde_json::to_vec_pretty(&release).map_err(|source_error| Error::Json {
            path: out.join("release.json"),
            source: source_error,
        })?;
    std::fs::write(stage.join("release.json"), &release_bytes).map_err(|source_error| {
        Error::Io {
            path: stage.join("release.json"),
            source: source_error,
        }
    })?;
    let mut all_files = files.clone();
    all_files.insert(
        "release.json".to_owned(),
        FileDigest {
            sha256: sha256_hex(&release_bytes),
            bytes: release_bytes.len() as u64,
        },
    );
    let card_markdown = render_card(&release, &all_files);
    std::fs::write(stage.join("CARD.md"), card_markdown.as_bytes()).map_err(|source_error| {
        Error::Io {
            path: stage.join("CARD.md"),
            source: source_error,
        }
    })?;
    all_files.insert(
        "CARD.md".to_owned(),
        FileDigest {
            sha256: sha256_hex(card_markdown.as_bytes()),
            bytes: card_markdown.len() as u64,
        },
    );
    let mut checksums = String::new();
    for (name, digest) in &all_files {
        checksums.push_str(&format!("{}  {}\n", digest.sha256, name));
    }
    std::fs::write(stage.join("checksums.sha256"), checksums.as_bytes()).map_err(
        |source_error| Error::Io {
            path: stage.join("checksums.sha256"),
            source: source_error,
        },
    )?;
    let staged_path = staged.keep();
    if let Err(error) = std::fs::rename(&staged_path, out) {
        let _ = std::fs::remove_dir_all(&staged_path);
        return Err(Error::Io {
            path: out.to_owned(),
            source: error,
        });
    }
    Ok(release)
}

fn validate_card_metadata(card: &CardMetadata) -> Result<(), Error> {
    if card.coverage.is_empty() || card.coverage.iter().any(|item| item.trim().is_empty()) {
        return Err(invalid(
            "bundle_card: coverage requires at least one non-empty entry",
        ));
    }
    if card.provenance.trim().is_empty()
        || card.permitted_uses.trim().is_empty()
        || card.verification.trim().is_empty()
    {
        return Err(invalid(
            "bundle_card: provenance, permitted_uses and verification are required",
        ));
    }
    if card.limits.is_empty() || card.limits.iter().any(|item| item.trim().is_empty()) {
        return Err(invalid(
            "bundle_card: limits requires at least one non-empty entry",
        ));
    }
    Ok(())
}

fn render_card(release: &ReleaseInfo, files: &BTreeMap<String, FileDigest>) -> String {
    let mut out = String::new();
    out.push_str("---\n");
    out.push_str(&format!(
        "pretty_name: \"{} {} {}\"\n",
        release.family,
        release.objective.as_str(),
        release.version
    ));
    out.push_str("language:\n- en\n");
    out.push_str("tags:\n- synthetic-tutoring\n");
    out.push_str(&format!("- {}\n", release.objective.as_str()));
    out.push_str("---\n\n");
    out.push_str(&format!(
        "# {} — {} ({})\n\n",
        release.family,
        release.objective.as_str(),
        release.version
    ));
    out.push_str(&format!(
        "- Objective: `{}`\n- Family: `{}`\n- Version: `{}`\n- Source manifest SHA-256: `{}`\n\n",
        release.objective.as_str(),
        release.family,
        release.version,
        release.source_manifest_sha256
    ));
    out.push_str("## Coverage\n\n");
    for item in &release.card.coverage {
        out.push_str(&format!("- {item}\n"));
    }
    out.push_str("\n## Provenance\n\n");
    out.push_str(release.card.provenance.trim());
    out.push_str("\n\n## Permitted uses\n\n");
    out.push_str(release.card.permitted_uses.trim());
    out.push_str("\n\n## Verification\n\n");
    out.push_str(release.card.verification.trim());
    out.push_str("\n\n## Limits\n\n");
    for item in &release.card.limits {
        out.push_str(&format!("- {item}\n"));
    }
    out.push_str("\n## Split counts\n\n| Split | Rows |\n| --- | ---: |\n");
    for (split, count) in &release.split_counts {
        out.push_str(&format!("| {split} | {count} |\n"));
    }
    out.push_str("\n## SHA-256 hashes\n\n| File | SHA-256 |\n| --- | --- |\n");
    for (name, digest) in files {
        out.push_str(&format!("| {name} | `{}` |\n", digest.sha256));
    }
    out
}

/// Verify bundle files, manifest digest, split counts, card sections, and checksums.
///
/// # Errors
/// Fails on any missing, extra, changed, or internally inconsistent bundle file.
pub fn verify_bundle(bundle_dir: &Path) -> Result<VerifiedBundle, Error> {
    let release: ReleaseInfo = crate::read_json(&bundle_dir.join("release.json"))?;
    if release.schema_version != 1 {
        return Err(invalid("bundle_schema_version: unsupported release schema"));
    }
    if release.family.trim().is_empty() || release.version.trim().is_empty() {
        return Err(invalid("bundle_identity: family and version are required"));
    }
    validate_card_metadata(&release.card)?;
    let checksums_text =
        std::fs::read_to_string(bundle_dir.join("checksums.sha256")).map_err(|source| {
            Error::Io {
                path: bundle_dir.join("checksums.sha256"),
                source,
            }
        })?;
    let mut listed: BTreeMap<String, String> = BTreeMap::new();
    for line in checksums_text.lines().filter(|l| !l.trim().is_empty()) {
        let (digest, name) = line
            .split_once("  ")
            .ok_or_else(|| invalid(format!("bundle_checksum: malformed line {line:?}")))?;
        if listed.insert(name.to_owned(), digest.to_owned()).is_some() {
            return Err(invalid(format!(
                "bundle_checksum: duplicate entry for {name}"
            )));
        }
    }
    let mut actual_names = BTreeSet::new();
    for entry in std::fs::read_dir(bundle_dir).map_err(|source| Error::Io {
        path: bundle_dir.to_owned(),
        source,
    })? {
        let entry = entry.map_err(|source| Error::Io {
            path: bundle_dir.to_owned(),
            source,
        })?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name != "checksums.sha256" {
            actual_names.insert(name);
        }
    }
    let listed_names: BTreeSet<String> = listed.keys().cloned().collect();
    if listed_names != actual_names {
        return Err(invalid(format!(
            "bundle_checksum_files: checksums list {:?} but directory has {:?}",
            listed_names, actual_names
        )));
    }
    if release.files.contains_key("release.json") || release.files.contains_key("CARD.md") {
        return Err(invalid(
            "bundle_files: release.json must not list itself or CARD.md",
        ));
    }
    let mut expected_listed: BTreeSet<String> = release.files.keys().cloned().collect();
    expected_listed.insert("release.json".to_owned());
    expected_listed.insert("CARD.md".to_owned());
    if expected_listed != listed_names {
        return Err(invalid(
            "bundle_checksum_files: release.json files do not match checksums.sha256",
        ));
    }
    let mut files_checked = 0_usize;
    for (name, expected) in &release.files {
        let path = bundle_dir.join(name);
        let (digest, bytes) = sha256_file(&path)?;
        if digest != expected.sha256 || bytes != expected.bytes {
            return Err(invalid(format!(
                "bundle_digest_mismatch: {name} has {digest}/{bytes}, recorded {}/{}",
                expected.sha256, expected.bytes
            )));
        }
        if listed.get(name).map(String::as_str) != Some(expected.sha256.as_str()) {
            return Err(invalid(format!("bundle_checksum_mismatch: {name}")));
        }
        files_checked += 1;
    }
    let (release_digest, _) = sha256_file(&bundle_dir.join("release.json"))?;
    if listed.get("release.json").map(String::as_str) != Some(release_digest.as_str()) {
        return Err(invalid("bundle_checksum_mismatch: release.json"));
    }
    let (card_digest, _) = sha256_file(&bundle_dir.join("CARD.md"))?;
    if listed.get("CARD.md").map(String::as_str) != Some(card_digest.as_str()) {
        return Err(invalid("bundle_checksum_mismatch: CARD.md"));
    }
    files_checked += 2;
    let sidecar =
        std::fs::read_to_string(bundle_dir.join("manifest.json.sha256")).map_err(|source| {
            Error::Io {
                path: bundle_dir.join("manifest.json.sha256"),
                source,
            }
        })?;
    let manifest_bytes =
        std::fs::read(bundle_dir.join("manifest.json")).map_err(|source| Error::Io {
            path: bundle_dir.join("manifest.json"),
            source,
        })?;
    let manifest_sha = sha256_hex(&manifest_bytes);
    if sidecar.trim() != manifest_sha || release.source_manifest_sha256 != manifest_sha {
        return Err(invalid(
            "bundle_manifest_hash: manifest.json does not match recorded SHA-256",
        ));
    }
    let manifest: serde_json::Value =
        serde_json::from_slice(&manifest_bytes).map_err(|source| Error::Json {
            path: bundle_dir.join("manifest.json"),
            source,
        })?;
    if manifest.get("family").and_then(|v| v.as_str()) != Some(release.family.as_str())
        || manifest.get("release").and_then(|v| v.as_str()) != Some(release.version.as_str())
    {
        return Err(invalid(
            "bundle_manifest_mismatch: manifest identity differs from release.json",
        ));
    }
    let mut row_ids = HashSet::new();
    let mut total_rows = 0_usize;
    for (split, expected_rows) in &release.split_counts {
        let name = format!("{split}.jsonl");
        let text = std::fs::read_to_string(bundle_dir.join(&name)).map_err(|source| Error::Io {
            path: bundle_dir.join(&name),
            source,
        })?;
        let mut count = 0_usize;
        for (index, line) in text.lines().filter(|l| !l.trim().is_empty()).enumerate() {
            let value: serde_json::Value =
                serde_json::from_str(line).map_err(|source| Error::Json {
                    path: bundle_dir.join(&name),
                    source,
                })?;
            let row_id = value
                .get("row_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    invalid(format!(
                        "bundle_row: {name} line {} has no row_id",
                        index + 1
                    ))
                })?;
            if !row_ids.insert(row_id.to_owned()) {
                return Err(invalid(format!(
                    "bundle_row_duplicate: {row_id} appears twice"
                )));
            }
            count += 1;
        }
        if count != *expected_rows {
            return Err(invalid(format!(
                "bundle_split_count: {name} has {count} rows, expected {expected_rows}"
            )));
        }
        total_rows += count;
        let manifest_count = manifest
            .get("counts")
            .and_then(|c| c.get("splits"))
            .and_then(|s| s.get(split))
            .and_then(|v| v.as_u64())
            .map(|v| v as usize);
        if manifest_count != Some(*expected_rows) {
            return Err(invalid(format!(
                "bundle_manifest_count: split {split} differs from manifest"
            )));
        }
    }
    let card = std::fs::read_to_string(bundle_dir.join("CARD.md")).map_err(|source| Error::Io {
        path: bundle_dir.join("CARD.md"),
        source,
    })?;
    for section in CARD_SECTIONS {
        if !card.contains(section) {
            return Err(invalid(format!(
                "bundle_card: CARD.md missing section {section:?}"
            )));
        }
    }
    if !card.contains(release.objective.as_str())
        || !card.contains(&release.family)
        || !card.contains(&release.version)
    {
        return Err(invalid(
            "bundle_card: CARD.md identity differs from release.json",
        ));
    }
    if !card.contains(&release.source_manifest_sha256) {
        return Err(invalid(
            "bundle_card: CARD.md missing source manifest digest",
        ));
    }
    for (name, digest) in &release.files {
        if !card.contains(&digest.sha256) || !card.contains(name.as_str()) {
            return Err(invalid(format!(
                "bundle_card: CARD.md missing digest for {name}"
            )));
        }
    }
    if !card.contains(&release_digest) {
        return Err(invalid("bundle_card: CARD.md missing release.json digest"));
    }
    Ok(VerifiedBundle {
        release,
        row_ids,
        files_checked,
        rows: total_rows,
    })
}

/// Read `release.json` without verifying the rest of the bundle.
///
/// # Errors
/// Fails when the file cannot be read or parsed.
pub fn read_release(bundle_dir: &Path) -> Result<ReleaseInfo, Error> {
    crate::read_json(&bundle_dir.join("release.json"))
}

/// Write a small JSON document atomically.
pub(crate) fn write_report(path: &Path, value: &impl Serialize) -> Result<(), Error> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|source| Error::Json {
        path: path.to_owned(),
        source,
    })?;
    crate::write_atomic(path, &bytes)
}
