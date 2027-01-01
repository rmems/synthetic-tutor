//! Serializable export rows, reports and the release manifest for CPT.

use std::collections::BTreeMap;

use serde::Serialize;
use tutor_schema::{
    DocumentGenerator, DocumentLineage, DocumentObjective, DocumentRights, DocumentVerification,
    QaDecision,
};

/// Staging/publish stage a rejected document came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Stage {
    /// Source binding, schema, evidence and rights checks.
    DocumentChecks,
    /// Held-out decontamination.
    Decontamination,
    /// Exact and near duplicate removal.
    Dedup,
}

impl Stage {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::DocumentChecks => "document_checks",
            Self::Decontamination => "decontamination",
            Self::Dedup => "dedup",
        }
    }

    pub(crate) fn order(self) -> u8 {
        match self {
            Self::DocumentChecks => 0,
            Self::Decontamination => 1,
            Self::Dedup => 2,
        }
    }
}

/// One rejected candidate document, written to `rejected/rejected.jsonl`.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct RejectedDocument {
    pub(crate) file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) document_id: Option<String>,
    pub(crate) stage: Stage,
    pub(crate) code: String,
    pub(crate) detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) document: Option<serde_json::Value>,
}

/// One model-visible training row in `{split}.jsonl`.
#[derive(Debug, Serialize)]
pub(crate) struct TrainingRow<'a> {
    pub(crate) document_id: &'a str,
    pub(crate) objective: DocumentObjective,
    pub(crate) topic: &'a str,
    pub(crate) split: crate::Split,
    pub(crate) lineage_id: &'a str,
    pub(crate) text: &'a str,
}

/// One non-teaching metadata row in `metadata.jsonl`.
#[derive(Debug, Serialize)]
pub(crate) struct MetadataRow<'a> {
    pub(crate) sidecar_version: u32,
    pub(crate) document_id: &'a str,
    pub(crate) document_version: u32,
    pub(crate) objective: DocumentObjective,
    pub(crate) topic: &'a str,
    pub(crate) split: crate::Split,
    pub(crate) text_sha256: String,
    pub(crate) text_bytes: u64,
    pub(crate) generator: &'a DocumentGenerator,
    pub(crate) lineage: &'a DocumentLineage,
    pub(crate) rights: &'a DocumentRights,
    pub(crate) qa: &'a QaDecision,
    pub(crate) verification: Option<&'a DocumentVerification>,
}

/// Digest and byte length of one written artifact.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct ArtifactMeta {
    pub(crate) sha256: String,
    pub(crate) bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) documents: Option<usize>,
}

/// Boundary and EOS policy a consumer must honor for the CPT export.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct BoundaryPolicy {
    pub(crate) record_boundary: &'static str,
    pub(crate) text_field: &'static str,
    pub(crate) chat_template: &'static str,
    pub(crate) eos_policy: &'static str,
    pub(crate) eos_token_embedded: bool,
}

impl BoundaryPolicy {
    pub(crate) fn standard() -> Self {
        Self {
            record_boundary: "one_document_per_jsonl_line",
            text_field: "text",
            chat_template: "none",
            eos_policy: "consumer_appends_eos_token",
            eos_token_embedded: false,
        }
    }
}

/// One shared CPT/SFT problem lineage present in this CPT release.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct SharedLineage {
    pub(crate) document_id: String,
    pub(crate) problem_id: String,
    pub(crate) split: crate::Split,
    pub(crate) sft_split: crate::Split,
    pub(crate) train_only: bool,
}

/// Cross-objective overlap summary against the SFT manifest.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct CrossObjective {
    pub(crate) sft_manifest: Vec<tutor_build::manifest::FileMeta>,
    pub(crate) shared_lineages: Vec<SharedLineage>,
    pub(crate) train_only_reuse: usize,
    pub(crate) policy: &'static str,
}

/// Contamination summary against the held-out eval set.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct ContaminationSummary {
    pub(crate) heldout_files: Vec<tutor_build::manifest::FileMeta>,
    pub(crate) matches: usize,
    pub(crate) rejected_by_reason: BTreeMap<String, usize>,
}

/// Counts recorded in the release report and manifest.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Counts {
    pub(crate) candidates: usize,
    pub(crate) accepted: usize,
    pub(crate) rejected: usize,
    pub(crate) unique_documents: usize,
    pub(crate) unique_lineages: usize,
    pub(crate) duplicate_removals: usize,
    pub(crate) verification_failures: usize,
    pub(crate) splits: BTreeMap<String, usize>,
    pub(crate) topics: BTreeMap<String, BTreeMap<String, usize>>,
    pub(crate) generators: BTreeMap<String, usize>,
    pub(crate) difficulty: BTreeMap<String, usize>,
    pub(crate) rejected_by_stage: BTreeMap<String, usize>,
    pub(crate) rejected_by_reason: BTreeMap<String, usize>,
}

/// Split report section.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct SplitReport {
    pub(crate) split_scheme: &'static str,
    pub(crate) split_ratios: BTreeMap<String, f64>,
    pub(crate) documents_by_split: BTreeMap<String, usize>,
    pub(crate) problems_by_split: BTreeMap<String, String>,
    pub(crate) near_duplicate_threshold: f64,
}

/// Machine-readable release report written to `report.json`.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Report {
    pub(crate) schema_version: u32,
    pub(crate) objective: DocumentObjective,
    pub(crate) family: String,
    pub(crate) release: String,
    pub(crate) counts: Counts,
    pub(crate) split_report: SplitReport,
    pub(crate) contamination: ContaminationSummary,
    pub(crate) cross_objective: CrossObjective,
    pub(crate) boundary_policy: BoundaryPolicy,
    pub(crate) token_counts: &'static str,
}

/// Input file digests recorded under `inputs`.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Inputs {
    pub(crate) problems: Vec<tutor_build::manifest::FileMeta>,
    pub(crate) documents: Vec<tutor_build::manifest::FileMeta>,
    pub(crate) heldout: Vec<tutor_build::manifest::FileMeta>,
    pub(crate) previous_manifest: Vec<tutor_build::manifest::FileMeta>,
    pub(crate) sft_manifest: Vec<tutor_build::manifest::FileMeta>,
}

/// Frozen split assignments recorded in the manifest.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct AssignmentsDoc {
    pub(crate) documents: BTreeMap<String, String>,
    pub(crate) problems: BTreeMap<String, String>,
}

/// Tool identity block.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Tool {
    pub(crate) name: &'static str,
    pub(crate) version: &'static str,
}

/// The CPT release manifest, written last and atomically.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct CptManifest {
    pub(crate) tool: Tool,
    pub(crate) manifest_version: u32,
    pub(crate) objective: DocumentObjective,
    pub(crate) family: String,
    pub(crate) release: String,
    pub(crate) document_schema_version: u32,
    pub(crate) split_scheme: &'static str,
    pub(crate) split_ratios: BTreeMap<String, f64>,
    pub(crate) near_duplicate_threshold: f64,
    pub(crate) boundary_policy: BoundaryPolicy,
    pub(crate) counts: Counts,
    pub(crate) contamination: ContaminationSummary,
    pub(crate) cross_objective: CrossObjective,
    pub(crate) inputs: Inputs,
    pub(crate) artifacts: BTreeMap<String, ArtifactMeta>,
    pub(crate) assignments: AssignmentsDoc,
}

/// Path-and-digest reference inside `local-manifest.json`.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct LocalArtifact {
    pub(crate) path: String,
    pub(crate) sha256: String,
    pub(crate) bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) documents: Option<usize>,
}

/// Local manifest consumed by the Agoge/Peira experiment issues.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct LocalManifest {
    pub(crate) manifest_version: u32,
    pub(crate) objective: DocumentObjective,
    pub(crate) family: String,
    pub(crate) release: String,
    pub(crate) tool: Tool,
    pub(crate) schema_version: u32,
    pub(crate) training: BTreeMap<String, LocalArtifact>,
    pub(crate) metadata_sidecar: LocalArtifact,
    pub(crate) report: LocalArtifact,
    pub(crate) qa_sample: LocalArtifact,
    pub(crate) heldout_subject_checks: LocalArtifact,
    pub(crate) schema: LocalArtifact,
    pub(crate) boundary_policy: BoundaryPolicy,
    pub(crate) lineage_fields: &'static str,
    pub(crate) lineage_split_index: BTreeMap<String, String>,
}

/// QA sample file prepared for human review.
#[derive(Debug, Serialize)]
pub(crate) struct QaSampleFile {
    pub(crate) schema_version: u32,
    pub(crate) objective: DocumentObjective,
    pub(crate) sample_size: usize,
    pub(crate) human_review: &'static str,
    pub(crate) documents: Vec<QaSampleDocument>,
}

/// One sampled document in `qa-sample.json`.
#[derive(Debug, Serialize)]
pub(crate) struct QaSampleDocument {
    pub(crate) document_id: String,
    pub(crate) split: crate::Split,
    pub(crate) topic: String,
    pub(crate) qa: QaDecision,
    pub(crate) verification: Option<DocumentVerification>,
    pub(crate) text: String,
}

/// One held-out record copied into `subject-checks.json` for independent
/// downstream scorers.
#[derive(Debug, Serialize)]
pub(crate) struct SubjectCheckRecord {
    pub(crate) record_sha256: String,
    pub(crate) record: serde_json::Value,
}

/// One held-out file's subject-check records.
#[derive(Debug, Serialize)]
pub(crate) struct SubjectCheckFile {
    pub(crate) path: String,
    pub(crate) sha256: String,
    pub(crate) bytes: u64,
    pub(crate) records: Vec<SubjectCheckRecord>,
}

/// Held-out subject checks kept separate from the training view.
#[derive(Debug, Serialize)]
pub(crate) struct SubjectChecks {
    pub(crate) schema_version: u32,
    pub(crate) purpose: &'static str,
    pub(crate) files: Vec<SubjectCheckFile>,
}
