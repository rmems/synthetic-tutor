//! Verified instructional document generator and continued-pretraining (CPT)
//! release export — issue
//! [#52](https://github.com/rmems/AI-ML-SWE-synthetic-tutor/issues/52).
//!
//! One [`build`] call:
//!
//! 1. loads verified source problems and either generates an original
//!    procedural lesson per problem or validates supplied document JSONL;
//! 2. binds every document to its source problem and independently replays
//!    every worked step and the final answer through [`tutor_verify`]
//!    ([`verify::verify_document`]), rejecting faulty intermediate steps,
//!    missing evidence, rights restrictions and dialogue-shaped inputs;
//! 3. decontaminates against the held-out eval set, deduplicates on rendered
//!    lesson text, assigns frozen train/validation/test splits keyed by the
//!    shared problem lineage (honoring an SFT release manifest read-only), and
//!    records deliberate CPT/SFT train-only overlap;
//! 4. publishes a document-only CPT JSONL view (`{split}.jsonl`), an
//!    auditable metadata sidecar (`metadata.jsonl`), a release report,
//!    deterministic QA sample, separate held-out subject checks, the document
//!    schema, checksums, a local manifest for downstream experiments, and the
//!    release manifest with its SHA-256 sidecar.
//!
//! The export is independently versioned from `tutor-build` and only writes
//! inside its output directory; an SFT release manifest is read-only input.

pub mod registry;
pub mod template;
pub mod verify;

mod export;

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use thiserror::Error;
use tutor_build::decontam::{self, HeldOut, HeldOutItem};
use tutor_build::dedup;
use tutor_build::input;
use tutor_build::manifest::{FileMeta, write_atomic};
pub use tutor_build::splits::Split;
use tutor_build::splits::{SPLIT_SCHEME, hash_split};
use tutor_schema::{DOCUMENT_SCHEMA_VERSION, DocumentObjective, InstructionalDocument, Problem};

pub use verify::{VerificationFailure, problem_sha256, verify_document};

use export::{
    ArtifactMeta, AssignmentsDoc, BoundaryPolicy, ContaminationSummary, Counts, CptManifest,
    CrossObjective, Inputs, LocalArtifact, LocalManifest, MetadataRow, QaSampleDocument,
    QaSampleFile, RejectedDocument, Report, SharedLineage, SplitReport, Stage, SubjectCheckFile,
    SubjectCheckRecord, SubjectChecks, Tool, TrainingRow,
};

/// Crate name recorded as the release tool name.
pub const TOOL_NAME: &str = "tutor-cpt";

/// Version of the local manifest and report documents.
pub const CPT_MANIFEST_VERSION: u32 = 1;

/// Sidecar version for `metadata.jsonl` rows.
pub const CPT_SIDECAR_VERSION: u32 = 1;

/// Settings for one CPT document build.
#[derive(Debug)]
pub struct BuildConfig {
    /// Dataset family name; also the default output folder.
    pub family: String,
    /// Release identifier recorded in the manifest (e.g. `v1`).
    pub release: String,
    /// Verified problems JSONL grounding the documents.
    pub problems: PathBuf,
    /// Supplied document files (`.json` / `.jsonl`); when empty, one
    /// procedural document is generated per verified problem.
    pub documents: Vec<PathBuf>,
    /// Held-out eval directory for decontamination (input only).
    pub heldout_dir: PathBuf,
    /// Output directory for the CPT release bundle.
    pub out_dir: PathBuf,
    /// Previous CPT manifest whose document/problem assignments stay frozen.
    pub previous_manifest: Option<PathBuf>,
    /// SFT release manifest read read-only to align problem splits and record
    /// train-only CPT/SFT lineage reuse.
    pub sft_manifest: Option<PathBuf>,
    /// Maximum number of documents copied into `qa-sample.json`.
    pub qa_sample_size: usize,
}

/// Summary of a finished CPT build.
#[derive(Debug)]
pub struct BuildReport {
    /// Candidate documents considered (problems generated or supplied lines).
    pub candidates: usize,
    /// Documents accepted into the export.
    pub accepted: usize,
    /// Candidate documents rejected with a reason code.
    pub rejected: usize,
    /// Accepted documents per split name (`train`, `validation`, `test`).
    pub split_counts: BTreeMap<String, usize>,
    /// Rejected candidates by stable reason code.
    pub rejected_by_reason: BTreeMap<String, usize>,
    /// Output directory the artifacts were written to.
    pub out_dir: PathBuf,
    /// Path of the release manifest (written last, atomically).
    pub manifest_path: PathBuf,
    /// SHA-256 of the release manifest, also stored in `manifest.json.sha256`.
    pub manifest_sha256: String,
}

/// Why a CPT build failed outright (as opposed to per-document rejections).
#[derive(Debug, Error)]
pub enum BuildError {
    /// An input file could not be read or parsed.
    #[error("{0}")]
    Input(String),
    /// The held-out directory could not be read.
    #[error("held-out directory: {0}")]
    HeldOut(String),
    /// The `--previous-manifest` file is not usable.
    #[error("previous manifest {path}: {reason}")]
    PreviousManifest {
        /// The `--previous-manifest` file.
        path: PathBuf,
        /// What is wrong with it.
        reason: String,
    },
    /// The `--sft-manifest` file is not usable.
    #[error("SFT manifest {path}: {reason}")]
    SftManifest {
        /// The `--sft-manifest` file.
        path: PathBuf,
        /// What is wrong with it.
        reason: String,
    },
    /// Frozen split assignments cannot all be honored.
    #[error("conflicting frozen split assignments: {0}")]
    FrozenConflict(String),
    /// A document or manifest could not be serialized.
    #[error("serialization failed: {0}")]
    Serialize(String),
    /// Writing an output artifact failed.
    #[error("cannot write {path}: {reason}")]
    Output {
        /// The artifact path.
        path: PathBuf,
        /// What went wrong.
        reason: String,
    },
}

impl BuildError {
    fn output(path: &Path, reason: impl Into<String>) -> Self {
        Self::Output {
            path: path.to_owned(),
            reason: reason.into(),
        }
    }
}

/// One accepted document ready for splitting and export.
#[derive(Debug)]
struct PreparedDoc {
    document: InstructionalDocument,
    text: String,
    split: Split,
}

/// Candidate document with its text fingerprints for decontamination/dedup.
#[derive(Debug)]
struct KeptCandidate {
    document: InstructionalDocument,
    text: String,
    fingerprint: dedup::Fingerprint,
    statement_fingerprint: Option<dedup::Fingerprint>,
    file: String,
    line: Option<usize>,
}

#[derive(Debug, Default, Clone)]
struct FrozenAssignments {
    documents: BTreeMap<String, Split>,
    problems: BTreeMap<String, Split>,
}

/// Deterministic split assigner honoring frozen document/problem splits.
#[derive(Debug, Default)]
struct Assigner {
    frozen_documents: BTreeMap<String, Split>,
    frozen_problems: BTreeMap<String, Split>,
    documents: BTreeMap<String, Split>,
    problems: BTreeMap<String, Split>,
    conflicts: Vec<String>,
}

impl Assigner {
    fn new(
        frozen_documents: BTreeMap<String, Split>,
        frozen_problems: BTreeMap<String, Split>,
    ) -> Self {
        Self {
            frozen_documents,
            frozen_problems,
            documents: BTreeMap::new(),
            problems: BTreeMap::new(),
            conflicts: Vec::new(),
        }
    }

    fn assign(&mut self, document_id: &str, problem_id: &str) -> Split {
        let problem_split = self
            .problems
            .get(problem_id)
            .or_else(|| self.frozen_problems.get(problem_id))
            .copied();
        let document_split = self.frozen_documents.get(document_id).copied();
        if let (Some(document_split), Some(problem_split)) = (document_split, problem_split)
            && document_split != problem_split
        {
            self.conflicts.push(format!(
                "document {document_id:?} is frozen to {} but problem {problem_id:?} resolves to {}",
                document_split.as_str(),
                problem_split.as_str()
            ));
        }
        let split = document_split
            .or(problem_split)
            .unwrap_or_else(|| hash_split(problem_id));
        self.problems.entry(problem_id.to_owned()).or_insert(split);
        self.documents.insert(document_id.to_owned(), split);
        split
    }

    fn is_frozen_document(&self, document_id: &str) -> bool {
        self.frozen_documents.contains_key(document_id)
    }

    fn conflicts(&self) -> &[String] {
        &self.conflicts
    }
}

/// Run the full CPT document pipeline and publish one release bundle.
///
/// # Errors
/// [`BuildError`] for unreadable inputs, unusable manifests, conflicting
/// frozen splits, or failed output writes. Per-document failures never abort
/// the build; they are recorded in `rejected/rejected.jsonl`.
pub fn build(config: &BuildConfig) -> Result<BuildReport, BuildError> {
    let problems = input::load_problems(&config.problems)
        .map_err(|error| BuildError::Input(error.to_string()))?;
    let heldout = decontam::load(&config.heldout_dir)
        .map_err(|error| BuildError::HeldOut(error.to_string()))?;
    let previous = load_previous(config.previous_manifest.as_deref(), &config.family)?;
    let sft = load_sft_manifest(config.sft_manifest.as_deref())?;

    let mut frozen_problems = previous.problems.clone();
    if let Some((_, sft_problems)) = &sft {
        for (problem_id, split) in sft_problems {
            if let Some(existing) = frozen_problems.get(problem_id)
                && existing != split
            {
                return Err(BuildError::FrozenConflict(format!(
                    "problem {problem_id:?} is frozen to {} by the previous CPT manifest and to {} by the SFT manifest",
                    existing.as_str(),
                    split.as_str()
                )));
            }
            frozen_problems.insert(problem_id.clone(), *split);
        }
    }
    let mut assigner = Assigner::new(previous.documents, frozen_problems);

    let (candidates, mut rejected, candidates_count) = collect_candidates(config, &problems)?;

    // Decontamination runs before dedup so a contaminated document cannot
    // suppress a clean near-duplicate.
    let mut clean = Vec::new();
    for candidate in candidates {
        if let Some((code, detail)) = contamination(&candidate, &heldout) {
            rejected.push(rejected_for_candidate(
                &candidate,
                Stage::Decontamination,
                code,
                detail,
            ));
        } else {
            clean.push(candidate);
        }
    }

    // Exact and near duplicate removal on normalized rendered lesson text.
    let mut kept: Vec<KeptCandidate> = Vec::new();
    for candidate in clean {
        if let Some(other) = kept
            .iter()
            .find(|other| other.fingerprint.document == candidate.fingerprint.document)
        {
            rejected.push(rejected_for_candidate(
                &candidate,
                Stage::Dedup,
                "exact_duplicate",
                format!(
                    "same normalized rendered text as document {:?}",
                    other.document.document_id
                ),
            ));
            continue;
        }
        if let Some((other, similarity)) = kept
            .iter()
            .map(|other| {
                (
                    other,
                    dedup::jaccard(&other.fingerprint.shingles, &candidate.fingerprint.shingles),
                )
            })
            .filter(|(_, similarity)| *similarity >= dedup::NEAR_DUPLICATE_THRESHOLD)
            .max_by(|a, b| a.1.total_cmp(&b.1))
        {
            rejected.push(rejected_for_candidate(
                &candidate,
                Stage::Dedup,
                "near_duplicate",
                format!(
                    "{similarity:.3} similar to document {:?} (threshold {})",
                    other.document.document_id,
                    dedup::NEAR_DUPLICATE_THRESHOLD
                ),
            ));
            continue;
        }
        kept.push(candidate);
    }

    // Assign splits in deterministic order: frozen documents first, then the
    // rest by document_id.
    kept.sort_by(|a, b| {
        (
            !assigner.is_frozen_document(&a.document.document_id),
            a.document.document_id.as_str(),
        )
            .cmp(&(
                !assigner.is_frozen_document(&b.document.document_id),
                b.document.document_id.as_str(),
            ))
    });
    let mut prepared: Vec<PreparedDoc> = Vec::with_capacity(kept.len());
    for candidate in kept {
        let split = assigner.assign(
            &candidate.document.document_id,
            &candidate.document.metadata.lineage.problem_id,
        );
        prepared.push(PreparedDoc {
            document: candidate.document,
            text: candidate.text,
            split,
        });
    }
    if !assigner.conflicts().is_empty() {
        return Err(BuildError::FrozenConflict(assigner.conflicts().join("; ")));
    }
    prepared.sort_by(|a, b| a.document.document_id.cmp(&b.document.document_id));

    sort_rejected(&mut rejected);

    let bundle = assemble_bundle(
        config,
        &problems,
        &heldout,
        &prepared,
        &rejected,
        candidates_count,
        &assigner,
        &sft,
    )?;
    let (manifest_path, manifest_sha256) = publish(config, &bundle)?;

    let mut split_counts = BTreeMap::new();
    for split in Split::ALL {
        split_counts.insert(
            split.as_str().to_owned(),
            prepared.iter().filter(|doc| doc.split == split).count(),
        );
    }
    let mut rejected_by_reason: BTreeMap<String, usize> = BTreeMap::new();
    for item in &rejected {
        *rejected_by_reason.entry(item.code.clone()).or_insert(0) += 1;
    }
    Ok(BuildReport {
        candidates: candidates_count,
        accepted: prepared.len(),
        rejected: rejected.len(),
        split_counts,
        rejected_by_reason,
        out_dir: config.out_dir.clone(),
        manifest_path,
        manifest_sha256,
    })
}

/// Parse a JSONL/JSON document input, classify, verify and collect candidates.
fn collect_candidates(
    config: &BuildConfig,
    problems: &BTreeMap<String, Problem>,
) -> Result<(Vec<KeptCandidate>, Vec<RejectedDocument>, usize), BuildError> {
    let mut candidates: Vec<KeptCandidate> = Vec::new();
    let mut rejected: Vec<RejectedDocument> = Vec::new();
    let mut candidates_count = 0usize;
    let mut seen_document_ids: HashSet<String> = HashSet::new();

    if config.documents.is_empty() {
        for problem in problems.values() {
            candidates_count += 1;
            let candidate = match template::generate_candidate(problem) {
                Ok(candidate) => candidate,
                Err(error) => {
                    rejected.push(RejectedDocument {
                        file: "<generated>".to_owned(),
                        line: None,
                        document_id: Some(format!("cpt:{}", problem.problem_id)),
                        stage: Stage::DocumentChecks,
                        code: error.code().to_owned(),
                        detail: error.to_string(),
                        document: None,
                    });
                    continue;
                }
            };
            let document = match verify::verify_document(&candidate, problem) {
                Ok(document) => document,
                Err(failure) => {
                    rejected.push(RejectedDocument {
                        file: "<generated>".to_owned(),
                        line: None,
                        document_id: Some(candidate.document_id.clone()),
                        stage: Stage::DocumentChecks,
                        code: failure.code.to_owned(),
                        detail: failure.detail,
                        document: None,
                    });
                    continue;
                }
            };
            if let Err(failure) = check_topics(&document) {
                rejected.push(RejectedDocument {
                    file: "<generated>".to_owned(),
                    line: None,
                    document_id: Some(document.document_id.clone()),
                    stage: Stage::DocumentChecks,
                    code: failure.0.to_owned(),
                    detail: failure.1,
                    document: None,
                });
                continue;
            }
            if !seen_document_ids.insert(document.document_id.clone()) {
                rejected.push(RejectedDocument {
                    file: "<generated>".to_owned(),
                    line: None,
                    document_id: Some(document.document_id.clone()),
                    stage: Stage::DocumentChecks,
                    code: "duplicate_document_id".to_owned(),
                    detail: format!("duplicate document_id {:?}", document.document_id),
                    document: None,
                });
                continue;
            }
            candidates.push(candidate_from_document(
                document,
                problems,
                "<generated>".to_owned(),
                None,
            ));
        }
    } else {
        let lines = input::load_rows(&config.documents)
            .map_err(|error| BuildError::Input(error.to_string()))?;
        for line in lines {
            candidates_count += 1;
            let value: serde_json::Value = match serde_json::from_str(&line.text) {
                Ok(value) => value,
                Err(error) => {
                    rejected.push(RejectedDocument {
                        file: line.file.display().to_string(),
                        line: line.line,
                        document_id: None,
                        stage: Stage::DocumentChecks,
                        code: "invalid_json".to_owned(),
                        detail: format!("not JSON: {error}"),
                        document: None,
                    });
                    continue;
                }
            };
            if let Some(reason) = dialogue_shaped_reason(&value) {
                rejected.push(RejectedDocument {
                    file: line.file.display().to_string(),
                    line: line.line,
                    document_id: value["document_id"].as_str().map(str::to_owned),
                    stage: Stage::DocumentChecks,
                    code: "dialogue_shaped_input".to_owned(),
                    detail: reason,
                    document: Some(value),
                });
                continue;
            }
            let document = match InstructionalDocument::from_value(value.clone()) {
                Ok(document) => document,
                Err(error) => {
                    rejected.push(RejectedDocument {
                        file: line.file.display().to_string(),
                        line: line.line,
                        document_id: value["document_id"].as_str().map(str::to_owned),
                        stage: Stage::DocumentChecks,
                        code: "document_schema_invalid".to_owned(),
                        detail: error.to_string(),
                        document: Some(value),
                    });
                    continue;
                }
            };
            if document.verification.is_none() {
                rejected.push(RejectedDocument {
                    file: line.file.display().to_string(),
                    line: line.line,
                    document_id: Some(document.document_id.clone()),
                    stage: Stage::DocumentChecks,
                    code: "missing_verification_evidence".to_owned(),
                    detail: "supplied document carries no verification block".to_owned(),
                    document: Some(value),
                });
                continue;
            }
            let Some(problem) = problems.get(&document.metadata.lineage.problem_id) else {
                rejected.push(RejectedDocument {
                    file: line.file.display().to_string(),
                    line: line.line,
                    document_id: Some(document.document_id.clone()),
                    stage: Stage::DocumentChecks,
                    code: "source_problem_missing".to_owned(),
                    detail: format!(
                        "source problem {:?} is not in the problems file",
                        document.metadata.lineage.problem_id
                    ),
                    document: Some(value),
                });
                continue;
            };
            if let Err(failure) = check_topics(&document) {
                rejected.push(RejectedDocument {
                    file: line.file.display().to_string(),
                    line: line.line,
                    document_id: Some(document.document_id.clone()),
                    stage: Stage::DocumentChecks,
                    code: failure.0.to_owned(),
                    detail: failure.1,
                    document: Some(value),
                });
                continue;
            }
            if !seen_document_ids.insert(document.document_id.clone()) {
                rejected.push(RejectedDocument {
                    file: line.file.display().to_string(),
                    line: line.line,
                    document_id: Some(document.document_id.clone()),
                    stage: Stage::DocumentChecks,
                    code: "duplicate_document_id".to_owned(),
                    detail: format!("duplicate document_id {:?}", document.document_id),
                    document: Some(value),
                });
                continue;
            }
            let verified = match verify::verify_document(&document, problem) {
                Ok(verified) => verified,
                Err(failure) => {
                    rejected.push(RejectedDocument {
                        file: line.file.display().to_string(),
                        line: line.line,
                        document_id: Some(document.document_id.clone()),
                        stage: Stage::DocumentChecks,
                        code: failure.code.to_owned(),
                        detail: failure.detail,
                        document: Some(value),
                    });
                    continue;
                }
            };
            candidates.push(candidate_from_document(
                verified,
                problems,
                line.file.display().to_string(),
                line.line,
            ));
        }
    }
    candidates.sort_by(|a, b| a.document.document_id.cmp(&b.document.document_id));
    Ok((candidates, rejected, candidates_count))
}

fn candidate_from_document(
    document: InstructionalDocument,
    problems: &BTreeMap<String, Problem>,
    file: String,
    line: Option<usize>,
) -> KeptCandidate {
    let text = document.render();
    let fingerprint = dedup::fingerprint(&text);
    let statement_fingerprint = problems
        .get(&document.metadata.lineage.problem_id)
        .map(|problem| dedup::fingerprint(&problem.statement));
    KeptCandidate {
        document,
        text,
        fingerprint,
        statement_fingerprint,
        file,
        line,
    }
}

fn check_topics(document: &InstructionalDocument) -> Result<(), (&'static str, String)> {
    if !registry::has_topic(&document.topic) {
        return Err((
            "unknown_topic",
            format!(
                "topic {:?} is not in curriculum/registry-v1.json",
                document.topic
            ),
        ));
    }
    for prerequisite in &document.prerequisites {
        if !registry::has_topic(prerequisite) {
            return Err((
                "unknown_prerequisite",
                format!("prerequisite {prerequisite:?} is not in curriculum/registry-v1.json"),
            ));
        }
    }
    let expected = registry::prerequisites(&document.topic).unwrap_or_default();
    if document.prerequisites != expected {
        return Err((
            "prerequisite_mismatch",
            format!(
                "prerequisites for {:?} are {:?}, expected registry prerequisites {:?}",
                document.topic, document.prerequisites, expected
            ),
        ));
    }
    Ok(())
}

/// Why a JSON value is a dialogue/SFT row rather than a CPT document.
fn dialogue_shaped_reason(value: &serde_json::Value) -> Option<String> {
    for field in ["messages", "turns", "row_id", "row_type"] {
        if value.get(field).is_some() {
            return Some(format!("dialogue/SFT field {field:?} is present"));
        }
    }
    if value.get("objective").and_then(serde_json::Value::as_str) == Some("sft") {
        return Some("objective is sft, not cpt".to_owned());
    }
    if let Some(kind) = value.get("kind").and_then(serde_json::Value::as_str)
        && (kind.contains("dialogue") || kind == tutor_schema::QUARANTINED_TEACHER_CANDIDATE)
    {
        return Some(format!("dialogue/teacher artifact kind {kind:?}"));
    }
    None
}

fn contamination(candidate: &KeptCandidate, heldout: &HeldOut) -> Option<(&'static str, String)> {
    let problem_id = &candidate.document.metadata.lineage.problem_id;
    if let Some(item) = heldout
        .items
        .iter()
        .find(|item| item.problem_ids.contains(problem_id))
    {
        return Some((
            "heldout_exact_match",
            format!("problem_id {problem_id:?} is held out by {}", item.origin),
        ));
    }
    let statement = candidate.statement_fingerprint.as_ref();
    if let Some(fingerprint) = statement
        && let Some(item) = heldout.items.iter().find(|item| {
            item.statement
                .as_ref()
                .is_some_and(|held| held.document == fingerprint.document)
        })
    {
        return Some((
            "heldout_exact_match",
            format!("problem statement matches {}", item.origin),
        ));
    }
    if let Some(item) = heldout
        .items
        .iter()
        .find(|item| item.fingerprint.document == candidate.fingerprint.document)
    {
        return Some((
            "heldout_exact_match",
            format!("normalized document text matches {}", item.origin),
        ));
    }
    heldout
        .items
        .iter()
        .filter(|item| !poses_different_math(item, statement))
        .map(|item| {
            let mut similarity =
                dedup::jaccard(&item.fingerprint.shingles, &candidate.fingerprint.shingles);
            if let (Some(held), Some(candidate)) = (&item.statement, statement) {
                similarity = similarity.max(dedup::jaccard(&held.shingles, &candidate.shingles));
            }
            (item, similarity)
        })
        .filter(|(_, similarity)| *similarity >= dedup::NEAR_DUPLICATE_THRESHOLD)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(item, similarity)| {
            (
                "heldout_near_match",
                format!(
                    "{similarity:.3} similar to {} (threshold {})",
                    item.origin,
                    dedup::NEAR_DUPLICATE_THRESHOLD
                ),
            )
        })
}

fn poses_different_math(item: &HeldOutItem, statement: Option<&dedup::Fingerprint>) -> bool {
    match (&item.statement, statement) {
        (Some(held), Some(candidate)) => {
            dedup::math_signature(&held.document) != dedup::math_signature(&candidate.document)
        }
        _ => false,
    }
}

fn rejected_for_candidate(
    candidate: &KeptCandidate,
    stage: Stage,
    code: &str,
    detail: String,
) -> RejectedDocument {
    RejectedDocument {
        file: candidate.file.clone(),
        line: candidate.line,
        document_id: Some(candidate.document.document_id.clone()),
        stage,
        code: code.to_owned(),
        detail,
        document: None,
    }
}

fn sort_rejected(rejected: &mut [RejectedDocument]) {
    rejected.sort_by(|a, b| {
        (
            a.stage.order(),
            a.code.as_str(),
            a.document_id.as_deref().unwrap_or(""),
            a.file.as_str(),
            a.line,
            a.detail.as_str(),
        )
            .cmp(&(
                b.stage.order(),
                b.code.as_str(),
                b.document_id.as_deref().unwrap_or(""),
                b.file.as_str(),
                b.line,
                b.detail.as_str(),
            ))
    });
}

fn load_previous(path: Option<&Path>, family: &str) -> Result<FrozenAssignments, BuildError> {
    let Some(path) = path else {
        return Ok(FrozenAssignments::default());
    };
    let fail = |reason: String| BuildError::PreviousManifest {
        path: path.to_owned(),
        reason,
    };
    let text =
        std::fs::read_to_string(path).map_err(|error| fail(format!("cannot read: {error}")))?;
    let manifest: serde_json::Value =
        serde_json::from_str(&text).map_err(|error| fail(format!("not JSON: {error}")))?;
    if manifest["tool"]["name"].as_str() != Some(TOOL_NAME) {
        return Err(fail(format!(
            "not a {TOOL_NAME} manifest (tool.name is not {TOOL_NAME:?})"
        )));
    }
    if let Some(other) = manifest["family"].as_str()
        && other != family
    {
        return Err(fail(format!(
            "manifest is for family {other:?}, not {family:?}"
        )));
    }
    let assignments = &manifest["assignments"];
    if assignments.is_null() {
        return Err(fail("manifest has no assignments record".to_owned()));
    }
    Ok(FrozenAssignments {
        documents: parse_split_map(&assignments["documents"])
            .map_err(|error| fail(format!("assignments.documents: {error}")))?,
        problems: parse_split_map(&assignments["problems"])
            .map_err(|error| fail(format!("assignments.problems: {error}")))?,
    })
}

type SftManifestAssignments = (FileMeta, BTreeMap<String, Split>);

fn load_sft_manifest(path: Option<&Path>) -> Result<Option<SftManifestAssignments>, BuildError> {
    let Some(path) = path else {
        return Ok(None);
    };
    let fail = |reason: String| BuildError::SftManifest {
        path: path.to_owned(),
        reason,
    };
    let meta = FileMeta::of(path).map_err(|error| fail(format!("cannot read: {error}")))?;
    let text =
        std::fs::read_to_string(path).map_err(|error| fail(format!("cannot read: {error}")))?;
    let manifest: serde_json::Value =
        serde_json::from_str(&text).map_err(|error| fail(format!("not JSON: {error}")))?;
    if manifest["tool"]["name"].as_str() != Some("tutor-build") {
        return Err(fail(
            "not a tutor-build manifest (tool.name is not \"tutor-build\")".to_owned(),
        ));
    }
    let assignments = &manifest["assignments"];
    if assignments.is_null() {
        return Err(fail("manifest has no assignments record".to_owned()));
    }
    let problems = parse_split_map(&assignments["problems"])
        .map_err(|error| fail(format!("assignments.problems: {error}")))?;
    Ok(Some((meta, problems)))
}

fn parse_split_map(value: &serde_json::Value) -> Result<BTreeMap<String, Split>, String> {
    let Some(map) = value.as_object() else {
        return Err("expected an object mapping ids to splits".to_owned());
    };
    let mut splits = BTreeMap::new();
    for (id, split) in map {
        let split: Split =
            serde_json::from_value(split.clone()).map_err(|error| format!("{id:?}: {error}"))?;
        splits.insert(id.clone(), split);
    }
    Ok(splits)
}

struct Bundle {
    files: BTreeMap<String, Vec<u8>>,
    manifest: Vec<u8>,
}

#[allow(clippy::too_many_arguments)]
fn assemble_bundle(
    config: &BuildConfig,
    problems: &BTreeMap<String, Problem>,
    heldout: &HeldOut,
    prepared: &[PreparedDoc],
    rejected: &[RejectedDocument],
    candidates_count: usize,
    assigner: &Assigner,
    sft: &Option<SftManifestAssignments>,
) -> Result<Bundle, BuildError> {
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();

    for split in Split::ALL {
        let mut rows: Vec<&PreparedDoc> =
            prepared.iter().filter(|doc| doc.split == split).collect();
        rows.sort_by(|a, b| a.document.document_id.cmp(&b.document.document_id));
        let bytes = jsonl_bytes(rows.iter().map(|doc| TrainingRow {
            document_id: &doc.document.document_id,
            objective: doc.document.objective,
            topic: &doc.document.topic,
            split,
            lineage_id: &doc.document.metadata.lineage.problem_id,
            text: &doc.text,
        }))?;
        files.insert(format!("{}.jsonl", split.as_str()), bytes);
    }

    let metadata_rows: Vec<MetadataRow<'_>> = prepared
        .iter()
        .map(|doc| MetadataRow {
            sidecar_version: CPT_SIDECAR_VERSION,
            document_id: &doc.document.document_id,
            document_version: doc.document.version,
            objective: doc.document.objective,
            topic: &doc.document.topic,
            split: doc.split,
            text_sha256: sha256_hex(doc.text.as_bytes()),
            text_bytes: doc.text.len() as u64,
            generator: &doc.document.metadata.generator,
            lineage: &doc.document.metadata.lineage,
            rights: &doc.document.metadata.rights,
            qa: &doc.document.metadata.qa,
            verification: doc.document.verification.as_ref(),
        })
        .collect();
    files.insert("metadata.jsonl".to_owned(), jsonl_bytes(&metadata_rows)?);
    files.insert(
        "rejected/rejected.jsonl".to_owned(),
        jsonl_bytes(rejected.iter())?,
    );

    let subject_checks = build_subject_checks(heldout)?;
    files.insert(
        "subject-checks.json".to_owned(),
        pretty_bytes(&subject_checks)?,
    );
    files.insert(
        "schema/document.schema.json".to_owned(),
        pretty_bytes(&tutor_schema::document_json_schema())?,
    );

    let counts = build_counts(prepared, rejected, candidates_count, problems);
    let contamination = build_contamination(heldout, rejected)?;
    let cross_objective = build_cross_objective(prepared, sft);
    let split_report = build_split_report(prepared, assigner, &counts);
    let report = Report {
        schema_version: CPT_MANIFEST_VERSION,
        objective: DocumentObjective::Cpt,
        family: config.family.clone(),
        release: config.release.clone(),
        counts: counts.clone(),
        split_report,
        contamination: contamination.clone(),
        cross_objective: cross_objective.clone(),
        boundary_policy: BoundaryPolicy::standard(),
        token_counts: "deferred_to_rm_2696",
    };
    files.insert("report.json".to_owned(), pretty_bytes(&report)?);

    let qa_sample = build_qa_sample(prepared, config.qa_sample_size);
    files.insert("qa-sample.json".to_owned(), pretty_bytes(&qa_sample)?);

    // Compute artifact digests for everything written so far.
    let mut training = BTreeMap::new();
    for split in Split::ALL {
        let name = format!("{}.jsonl", split.as_str());
        let meta = artifact_meta(&files, &name, prepared, rejected, &qa_sample)?;
        training.insert(
            split.as_str().to_owned(),
            LocalArtifact {
                path: name,
                sha256: meta.sha256,
                bytes: meta.bytes,
                documents: meta.documents,
            },
        );
    }
    let metadata_meta = artifact_meta(&files, "metadata.jsonl", prepared, rejected, &qa_sample)?;
    let report_meta = artifact_meta(&files, "report.json", prepared, rejected, &qa_sample)?;
    let qa_meta = artifact_meta(&files, "qa-sample.json", prepared, rejected, &qa_sample)?;
    let subject_meta = artifact_meta(
        &files,
        "subject-checks.json",
        prepared,
        rejected,
        &qa_sample,
    )?;
    let schema_meta = artifact_meta(
        &files,
        "schema/document.schema.json",
        prepared,
        rejected,
        &qa_sample,
    )?;

    let lineage_split_index: BTreeMap<String, String> = prepared
        .iter()
        .map(|doc| {
            (
                doc.document.metadata.lineage.problem_id.clone(),
                doc.split.as_str().to_owned(),
            )
        })
        .collect();
    let local_manifest = LocalManifest {
        manifest_version: CPT_MANIFEST_VERSION,
        objective: DocumentObjective::Cpt,
        family: config.family.clone(),
        release: config.release.clone(),
        tool: Tool {
            name: TOOL_NAME,
            version: env!("CARGO_PKG_VERSION"),
        },
        schema_version: DOCUMENT_SCHEMA_VERSION,
        training,
        metadata_sidecar: LocalArtifact {
            path: "metadata.jsonl".to_owned(),
            sha256: metadata_meta.sha256,
            bytes: metadata_meta.bytes,
            documents: metadata_meta.documents,
        },
        report: LocalArtifact {
            path: "report.json".to_owned(),
            sha256: report_meta.sha256,
            bytes: report_meta.bytes,
            documents: report_meta.documents,
        },
        qa_sample: LocalArtifact {
            path: "qa-sample.json".to_owned(),
            sha256: qa_meta.sha256,
            bytes: qa_meta.bytes,
            documents: qa_meta.documents,
        },
        heldout_subject_checks: LocalArtifact {
            path: "subject-checks.json".to_owned(),
            sha256: subject_meta.sha256,
            bytes: subject_meta.bytes,
            documents: subject_meta.documents,
        },
        schema: LocalArtifact {
            path: "schema/document.schema.json".to_owned(),
            sha256: schema_meta.sha256,
            bytes: schema_meta.bytes,
            documents: schema_meta.documents,
        },
        boundary_policy: BoundaryPolicy::standard(),
        lineage_fields: "document_id, lineage_id (= canonical problem_id), split in metadata.jsonl",
        lineage_split_index,
    };
    files.insert(
        "local-manifest.json".to_owned(),
        pretty_bytes(&local_manifest)?,
    );

    let mut checksum_lines: Vec<String> = files
        .iter()
        .map(|(name, bytes)| format!("{}  {name}", sha256_hex(bytes)))
        .collect();
    checksum_lines.sort();
    let mut checksum_bytes = checksum_lines.join("\n");
    checksum_bytes.push('\n');
    files.insert("checksums.sha256".to_owned(), checksum_bytes.into_bytes());

    let mut artifacts = BTreeMap::new();
    for name in files.keys() {
        artifacts.insert(
            name.clone(),
            artifact_meta(&files, name, prepared, rejected, &qa_sample)?,
        );
    }

    let inputs = Inputs {
        problems: vec![FileMeta::of(&config.problems).map_err(|error| {
            BuildError::Input(format!("{}: {error}", config.problems.display()))
        })?],
        documents: config
            .documents
            .iter()
            .map(|path| {
                FileMeta::of(path)
                    .map_err(|error| BuildError::Input(format!("{}: {error}", path.display())))
            })
            .collect::<Result<_, _>>()?,
        heldout: heldout
            .files
            .iter()
            .map(|path| {
                FileMeta::of(path)
                    .map_err(|error| BuildError::HeldOut(format!("{}: {error}", path.display())))
            })
            .collect::<Result<_, _>>()?,
        previous_manifest: config
            .previous_manifest
            .iter()
            .map(|path| {
                FileMeta::of(path).map_err(|error| BuildError::PreviousManifest {
                    path: path.clone(),
                    reason: error.to_string(),
                })
            })
            .collect::<Result<_, _>>()?,
        sft_manifest: sft.iter().map(|(meta, _)| meta.clone()).collect(),
    };

    let assignments = AssignmentsDoc {
        documents: assigner
            .documents
            .iter()
            .filter(|(id, _)| prepared.iter().any(|doc| &doc.document.document_id == *id))
            .map(|(id, split)| (id.clone(), split.as_str().to_owned()))
            .collect(),
        problems: assigner
            .problems
            .iter()
            .map(|(id, split)| (id.clone(), split.as_str().to_owned()))
            .collect(),
    };

    let manifest = CptManifest {
        tool: Tool {
            name: TOOL_NAME,
            version: env!("CARGO_PKG_VERSION"),
        },
        manifest_version: CPT_MANIFEST_VERSION,
        objective: DocumentObjective::Cpt,
        family: config.family.clone(),
        release: config.release.clone(),
        document_schema_version: DOCUMENT_SCHEMA_VERSION,
        split_scheme: SPLIT_SCHEME,
        split_ratios: split_ratios(),
        near_duplicate_threshold: dedup::NEAR_DUPLICATE_THRESHOLD,
        boundary_policy: BoundaryPolicy::standard(),
        counts,
        contamination,
        cross_objective,
        inputs,
        artifacts,
        assignments,
    };

    Ok(Bundle {
        files,
        manifest: pretty_bytes(&manifest)?,
    })
}

fn artifact_meta(
    files: &BTreeMap<String, Vec<u8>>,
    name: &str,
    prepared: &[PreparedDoc],
    rejected: &[RejectedDocument],
    qa_sample: &QaSampleFile,
) -> Result<ArtifactMeta, BuildError> {
    let bytes = files
        .get(name)
        .ok_or_else(|| BuildError::Serialize(format!("missing assembled artifact {name:?}")))?;
    Ok(ArtifactMeta {
        sha256: sha256_hex(bytes),
        bytes: bytes.len() as u64,
        documents: document_count_for(name, prepared, rejected, qa_sample),
    })
}

fn document_count_for(
    name: &str,
    prepared: &[PreparedDoc],
    rejected: &[RejectedDocument],
    qa_sample: &QaSampleFile,
) -> Option<usize> {
    match name {
        "train.jsonl" => Some(
            prepared
                .iter()
                .filter(|doc| doc.split == Split::Train)
                .count(),
        ),
        "validation.jsonl" => Some(
            prepared
                .iter()
                .filter(|doc| doc.split == Split::Validation)
                .count(),
        ),
        "test.jsonl" => Some(
            prepared
                .iter()
                .filter(|doc| doc.split == Split::Test)
                .count(),
        ),
        "metadata.jsonl" => Some(prepared.len()),
        "rejected/rejected.jsonl" => Some(rejected.len()),
        "qa-sample.json" => Some(qa_sample.documents.len()),
        _ => None,
    }
}

fn split_ratios() -> BTreeMap<String, f64> {
    BTreeMap::from([
        ("train".to_owned(), 90.0),
        ("validation".to_owned(), 5.0),
        ("test".to_owned(), 5.0),
    ])
}

const VERIFICATION_FAILURE_CODES: &[&str] = &[
    "faulty_intermediate_step",
    "answer_mismatch",
    "overflow",
    "source_problem_invalid",
    "source_problem_unverified",
    "source_problem_mismatch",
    "document_schema_invalid",
    "missing_verification_evidence",
    "invalid_verification_evidence",
    "invalid_independent_check",
    "verification_failed",
    "unsupported_problem_kind",
];

fn build_counts(
    prepared: &[PreparedDoc],
    rejected: &[RejectedDocument],
    candidates_count: usize,
    problems: &BTreeMap<String, Problem>,
) -> Counts {
    let mut splits = BTreeMap::new();
    for split in Split::ALL {
        splits.insert(
            split.as_str().to_owned(),
            prepared.iter().filter(|doc| doc.split == split).count(),
        );
    }
    let mut topics: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    let mut generators: BTreeMap<String, usize> = BTreeMap::new();
    let mut difficulty: BTreeMap<String, usize> = BTreeMap::new();
    let mut lineages = BTreeSet::new();
    for doc in prepared {
        *topics
            .entry(doc.document.topic.clone())
            .or_default()
            .entry(doc.split.as_str().to_owned())
            .or_insert(0) += 1;
        *generators
            .entry(doc.document.metadata.generator.name.clone())
            .or_insert(0) += 1;
        lineages.insert(doc.document.metadata.lineage.problem_id.clone());
        let label = problems
            .get(&doc.document.metadata.lineage.problem_id)
            .map(|problem| {
                format!(
                    "max_degree={},coefficient_bound={},point_bound={}",
                    problem.difficulty.max_degree,
                    problem.difficulty.coefficient_bound,
                    problem.difficulty.point_bound
                )
            })
            .unwrap_or_else(|| "unknown".to_owned());
        *difficulty.entry(label).or_insert(0) += 1;
    }
    let mut rejected_by_stage: BTreeMap<String, usize> = BTreeMap::new();
    let mut rejected_by_reason: BTreeMap<String, usize> = BTreeMap::new();
    let mut duplicate_removals = 0usize;
    let mut verification_failures = 0usize;
    for item in rejected {
        *rejected_by_stage
            .entry(item.stage.as_str().to_owned())
            .or_insert(0) += 1;
        *rejected_by_reason.entry(item.code.clone()).or_insert(0) += 1;
        if item.stage == Stage::Dedup {
            duplicate_removals += 1;
        }
        if item.stage == Stage::DocumentChecks
            && VERIFICATION_FAILURE_CODES.contains(&item.code.as_str())
        {
            verification_failures += 1;
        }
    }
    Counts {
        candidates: candidates_count,
        accepted: prepared.len(),
        rejected: rejected.len(),
        unique_documents: prepared.len(),
        unique_lineages: lineages.len(),
        duplicate_removals,
        verification_failures,
        splits,
        topics,
        generators,
        difficulty,
        rejected_by_stage,
        rejected_by_reason,
    }
}

fn build_contamination(
    heldout: &HeldOut,
    rejected: &[RejectedDocument],
) -> Result<ContaminationSummary, BuildError> {
    let heldout_files = heldout
        .files
        .iter()
        .map(|path| {
            FileMeta::of(path)
                .map_err(|error| BuildError::HeldOut(format!("{}: {error}", path.display())))
        })
        .collect::<Result<_, _>>()?;
    let mut rejected_by_reason = BTreeMap::new();
    let mut matches = 0usize;
    for item in rejected
        .iter()
        .filter(|item| item.stage == Stage::Decontamination)
    {
        matches += 1;
        *rejected_by_reason.entry(item.code.clone()).or_insert(0) += 1;
    }
    Ok(ContaminationSummary {
        heldout_files,
        matches,
        rejected_by_reason,
    })
}

fn build_cross_objective(
    prepared: &[PreparedDoc],
    sft: &Option<SftManifestAssignments>,
) -> CrossObjective {
    let (sft_files, sft_problems) = match sft {
        Some((meta, problems)) => (vec![meta.clone()], Some(problems)),
        None => (Vec::new(), None),
    };
    let mut shared_lineages = Vec::new();
    if let Some(sft_problems) = sft_problems {
        for doc in prepared {
            let problem_id = &doc.document.metadata.lineage.problem_id;
            if let Some(sft_split) = sft_problems.get(problem_id) {
                shared_lineages.push(SharedLineage {
                    document_id: doc.document.document_id.clone(),
                    problem_id: problem_id.clone(),
                    split: doc.split,
                    sft_split: *sft_split,
                    train_only: doc.split == Split::Train && *sft_split == Split::Train,
                });
            }
        }
    }
    shared_lineages.sort_by(|a, b| a.document_id.cmp(&b.document_id));
    let train_only_reuse = shared_lineages
        .iter()
        .filter(|entry| entry.train_only)
        .count();
    CrossObjective {
        sft_manifest: sft_files,
        shared_lineages,
        train_only_reuse,
        policy: "shared problem lineages keep one split across CPT and SFT; train-only reuse is recorded separately",
    }
}

fn build_split_report(
    prepared: &[PreparedDoc],
    assigner: &Assigner,
    counts: &Counts,
) -> SplitReport {
    let retained_problems: BTreeSet<&str> = prepared
        .iter()
        .map(|doc| doc.document.metadata.lineage.problem_id.as_str())
        .collect();
    let problems_by_split = assigner
        .problems
        .iter()
        .filter(|(id, _)| retained_problems.contains(id.as_str()))
        .map(|(id, split)| (id.clone(), split.as_str().to_owned()))
        .collect();
    SplitReport {
        split_scheme: SPLIT_SCHEME,
        split_ratios: split_ratios(),
        documents_by_split: counts.splits.clone(),
        problems_by_split,
        near_duplicate_threshold: dedup::NEAR_DUPLICATE_THRESHOLD,
    }
}

fn build_qa_sample(prepared: &[PreparedDoc], sample_size: usize) -> QaSampleFile {
    let mut groups: BTreeMap<Split, Vec<&PreparedDoc>> = BTreeMap::new();
    for split in Split::ALL {
        let mut group: Vec<&PreparedDoc> =
            prepared.iter().filter(|doc| doc.split == split).collect();
        group.sort_by(|a, b| a.document.document_id.cmp(&b.document.document_id));
        groups.insert(split, group);
    }
    let mut picked: Vec<&PreparedDoc> = Vec::new();
    let mut index = 0usize;
    while picked.len() < sample_size {
        let mut any = false;
        for split in Split::ALL {
            if picked.len() >= sample_size {
                break;
            }
            if let Some(doc) = groups.get(&split).and_then(|group| group.get(index)) {
                picked.push(*doc);
                any = true;
            }
        }
        if !any {
            break;
        }
        index += 1;
    }
    picked.sort_by(|a, b| a.document.document_id.cmp(&b.document.document_id));
    let documents = picked
        .into_iter()
        .map(|doc| QaSampleDocument {
            document_id: doc.document.document_id.clone(),
            split: doc.split,
            topic: doc.document.topic.clone(),
            qa: doc.document.metadata.qa.clone(),
            verification: doc.document.verification.clone(),
            text: doc.text.clone(),
        })
        .collect::<Vec<_>>();
    QaSampleFile {
        schema_version: CPT_MANIFEST_VERSION,
        objective: DocumentObjective::Cpt,
        sample_size: documents.len(),
        human_review: "pending_release_qa",
        documents,
    }
}

fn build_subject_checks(heldout: &HeldOut) -> Result<SubjectChecks, BuildError> {
    let mut files = Vec::new();
    for path in &heldout.files {
        let meta = FileMeta::of(path)
            .map_err(|error| BuildError::HeldOut(format!("{}: {error}", path.display())))?;
        let text = std::fs::read_to_string(path)
            .map_err(|error| BuildError::Input(format!("{}: {error}", path.display())))?;
        let mut records = Vec::new();
        let is_jsonl = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("jsonl"));
        if is_jsonl {
            for line in text.lines().filter(|line| !line.trim().is_empty()) {
                let value: serde_json::Value = serde_json::from_str(line)
                    .map_err(|error| BuildError::Input(format!("{}: {error}", path.display())))?;
                records.push(subject_record(value)?);
            }
        } else if !text.trim().is_empty() {
            let value: serde_json::Value = serde_json::from_str(&text)
                .map_err(|error| BuildError::Input(format!("{}: {error}", path.display())))?;
            records.push(subject_record(value)?);
        }
        files.push(SubjectCheckFile {
            path: meta.path,
            sha256: meta.sha256,
            bytes: meta.bytes,
            records,
        });
    }
    Ok(SubjectChecks {
        schema_version: CPT_MANIFEST_VERSION,
        purpose: "separate held-out subject checks for downstream task-quality scorers; never used for training",
        files,
    })
}

fn subject_record(record: serde_json::Value) -> Result<SubjectCheckRecord, BuildError> {
    let canonical =
        serde_json::to_string(&record).map_err(|error| BuildError::Serialize(error.to_string()))?;
    Ok(SubjectCheckRecord {
        record_sha256: sha256_hex(canonical.as_bytes()),
        record,
    })
}

fn jsonl_bytes<T: serde::Serialize>(
    items: impl IntoIterator<Item = T>,
) -> Result<Vec<u8>, BuildError> {
    let mut out = Vec::new();
    for item in items {
        let mut line = serde_json::to_string(&item)
            .map_err(|error| BuildError::Serialize(error.to_string()))?;
        line.push('\n');
        out.extend_from_slice(line.as_bytes());
    }
    Ok(out)
}

fn pretty_bytes<T: serde::Serialize>(value: &T) -> Result<Vec<u8>, BuildError> {
    let mut text = serde_json::to_string_pretty(value)
        .map_err(|error| BuildError::Serialize(error.to_string()))?;
    text.push('\n');
    Ok(text.into_bytes())
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

struct LockGuard(PathBuf);

impl Drop for LockGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn publish(config: &BuildConfig, bundle: &Bundle) -> Result<(PathBuf, String), BuildError> {
    let out_dir = &config.out_dir;
    std::fs::create_dir_all(out_dir)
        .map_err(|error| BuildError::output(out_dir, error.to_string()))?;
    let canonical_out = std::fs::canonicalize(out_dir)
        .map_err(|error| BuildError::output(out_dir, error.to_string()))?;
    let canonical_heldout = std::fs::canonicalize(&config.heldout_dir)
        .map_err(|error| BuildError::HeldOut(error.to_string()))?;
    if canonical_out.starts_with(&canonical_heldout)
        || canonical_heldout.starts_with(&canonical_out)
    {
        return Err(BuildError::output(
            out_dir,
            "output directory overlaps the held-out tree, which is input-only",
        ));
    }

    let manifest_path = out_dir.join("manifest.json");
    if let Ok(text) = std::fs::read_to_string(&manifest_path) {
        let owned = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|doc| doc["tool"]["name"].as_str().map(str::to_owned))
            .is_some_and(|name| name == TOOL_NAME);
        if !owned {
            return Err(BuildError::output(
                &manifest_path,
                format!("exists and was not written by {TOOL_NAME}; refusing to overwrite it"),
            ));
        }
    }
    if let Some(previous) = config.previous_manifest.as_deref() {
        let same = match (
            std::fs::canonicalize(previous),
            std::fs::canonicalize(&manifest_path),
        ) {
            (Ok(previous), Ok(target)) => previous == target,
            _ => false,
        };
        if same {
            return Err(BuildError::output(
                &manifest_path,
                "is also --previous-manifest; copy the previous release's manifest to its own path first",
            ));
        }
    }

    let lock_path = out_dir.join(".tutor-cpt.lock");
    match std::fs::File::create_new(&lock_path) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(BuildError::output(
                &lock_path,
                "another tutor-cpt run may be writing here; remove the stale lock file if none is",
            ));
        }
        Err(error) => return Err(BuildError::output(&lock_path, error.to_string())),
    }
    let _lock = LockGuard(lock_path);

    // Stage every artifact first; only after all writes succeed retract the
    // old manifest and rename staged files into place.
    let mut staged: Vec<(PathBuf, PathBuf)> = Vec::new();
    let stage_result: Result<(), BuildError> = (|| {
        for (name, bytes) in &bundle.files {
            let target = out_dir.join(name);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| BuildError::output(parent, error.to_string()))?;
            }
            let staging = staging_path(&target);
            std::fs::write(&staging, bytes)
                .map_err(|error| BuildError::output(&staging, error.to_string()))?;
            staged.push((staging, target));
        }
        Ok(())
    })();
    if let Err(error) = stage_result {
        for (staging, _) in &staged {
            let _ = std::fs::remove_file(staging);
        }
        return Err(error);
    }

    for name in ["manifest.json", "manifest.json.sha256"] {
        let path = out_dir.join(name);
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                cleanup_staged(&staged);
                return Err(BuildError::output(&path, error.to_string()));
            }
        }
    }
    for (staging, target) in &staged {
        if let Err(error) = std::fs::rename(staging, target) {
            cleanup_staged(&staged);
            return Err(BuildError::output(target, error.to_string()));
        }
    }

    write_atomic(&manifest_path, &bundle.manifest)
        .map_err(|error| BuildError::output(&manifest_path, error.to_string()))?;
    let digest = sha256_hex(&bundle.manifest);
    let sidecar = out_dir.join("manifest.json.sha256");
    write_atomic(&sidecar, format!("{digest}  manifest.json\n").as_bytes())
        .map_err(|error| BuildError::output(&sidecar, error.to_string()))?;
    Ok((manifest_path, digest))
}

fn staging_path(target: &Path) -> PathBuf {
    let mut path = target.as_os_str().to_owned();
    path.push(".staging");
    PathBuf::from(path)
}

fn cleanup_staged(staged: &[(PathBuf, PathBuf)]) {
    for (staging, target) in staged {
        let _ = std::fs::remove_file(staging);
        let _ = std::fs::remove_file(target);
    }
}
