//! Instructional documents for continued pretraining (CPT) — the contract of
//! `schemas/document.schema.json`.
//!
//! A document is a standalone worked lesson: learning objective, prerequisites,
//! definitions and assumptions, domain restrictions, a worked derivation with
//! machine-replayable claims, a final result and an independent check. Identity,
//! rights, generator/verifier revisions, seeds, lineage and QA decisions live
//! in [`DocumentMetadata`] and [`DocumentVerification`], never in the rendered
//! teaching text ([`InstructionalDocument::render`]).
//!
//! [`InstructionalDocument::validate`] checks the schema constraints serde
//! cannot express. [`InstructionalDocument::validate_for_release`] additionally
//! requires independent verification evidence with every required check
//! passed. Deep arithmetic replay and source-problem binding live in
//! `tutor-cpt` and `tutor-verify`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    Answer, MAX_SEED, MAX_STEPS, SchemaError, Step, invalid, is_valid_topic, validate_step,
};

/// Current `schema_version` of [`InstructionalDocument`].
pub const DOCUMENT_SCHEMA_VERSION: u32 = 1;

/// Largest number of entries in a document list (prerequisites, definitions,
/// assumptions, domain restrictions, verification checks).
pub const MAX_DOCUMENT_LIST: usize = 32;

/// Verification check IDs every releasable document must carry, all passing.
pub const REQUIRED_DOCUMENT_CHECKS: &[&str] = &[
    "source_verification",
    "source_problem_binding",
    "step_replay",
    "answer_recompute",
    "domain_bounds",
    "rights_training",
];

/// Training objective a document belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DocumentObjective {
    /// Continued pretraining: the rendered document is target text.
    Cpt,
}

/// A term defined before the derivation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    /// The term being defined.
    pub term: String,
    /// What the term means in this lesson.
    pub definition: String,
}

/// One public worked step: a teaching explanation plus its replayable claim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkedStep {
    /// Public explanation of the step, shown in the rendered lesson.
    pub explanation: String,
    /// Machine-replayable arithmetic claim the explanation states.
    pub claim: Step,
}

/// The document's final result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FinalResult {
    /// Public sentence stating the result.
    pub statement: String,
    /// Structured answer, checked against the independently recomputed value.
    pub answer: Answer,
}

/// The model-visible independent check section of a lesson.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IndependentCheck {
    /// Public description of the independent check.
    pub explanation: String,
    /// Verification method name; must match the evidence method.
    pub method: String,
}

/// Lineage shared with the SFT dialogue export for the same problem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocumentLineage {
    /// Canonical problem ID shared by the CPT document and SFT dialogues.
    pub problem_id: String,
    /// Underlying problem generator name.
    pub problem_generator: String,
    /// Underlying problem generator version.
    pub problem_generator_version: u32,
    /// Underlying problem generator seed.
    pub problem_seed: u64,
    /// SHA-256 of the canonical source problem JSON, including its verification.
    pub source_problem_sha256: String,
    /// Representation variant, e.g. `worked_document`.
    pub variant: String,
}

/// Source permissions recorded on a document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocumentRights {
    /// Source channel, e.g. `procedural`.
    pub source: String,
    /// Rights-registry entry relied on, e.g. `procedural`.
    pub rights_entry: String,
    /// Whether the content may be used for training.
    pub training_allowed: bool,
    /// Whether the content may be redistributed or published.
    pub redistribution_allowed: bool,
}

/// The generator identity and seed that produced the document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocumentGenerator {
    /// Generator name.
    pub name: String,
    /// Generator version; bump whenever output for a seed changes.
    pub version: u32,
    /// Runtime that produced the document (rustc version or Julia version).
    pub runtime_version: String,
    /// Seed in `0..=MAX_SEED`.
    pub seed: u64,
}

/// QA state of a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QaStatus {
    /// No QA pass has been recorded yet.
    Unreviewed,
    /// A sampled QA review passed.
    SampledAndPassed,
    /// A human reviewed the document.
    HumanReviewed,
}

/// Recorded QA decision for a document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QaDecision {
    /// Current QA status.
    pub status: QaStatus,
    /// Optional reviewer or decision note.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Non-teaching metadata kept out of the rendered lesson text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocumentMetadata {
    /// Generator revision and seed.
    pub generator: DocumentGenerator,
    /// Shared problem lineage.
    pub lineage: DocumentLineage,
    /// Source permissions.
    pub rights: DocumentRights,
    /// QA decision.
    pub qa: QaDecision,
}

/// Outcome of one verification check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckResult {
    /// The check passed.
    Pass,
    /// The check failed.
    Fail,
}

/// One machine-readable verification check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckRecord {
    /// Stable check ID, e.g. `step_replay`.
    pub check: String,
    /// Pass or fail.
    pub result: CheckResult,
    /// Human-readable evidence detail.
    pub detail: String,
}

/// Machine-readable independent verification evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocumentVerification {
    /// Verification method, e.g. `rust_recompute_steps_replay`.
    pub method: String,
    /// Verifier name, e.g. `tutor-verify`.
    pub verifier: String,
    /// Verifier crate revision.
    pub verifier_version: String,
    /// Source problem ID the evidence is bound to.
    pub source_problem_id: String,
    /// SHA-256 of the canonical source problem JSON.
    pub source_problem_sha256: String,
    /// Answer independently recomputed from the source parameters.
    pub recomputed_answer: Answer,
    /// Per-check outcomes.
    pub checks: Vec<CheckRecord>,
}

/// A standalone CPT instructional document.
///
/// Deserialization rejects unknown fields and [`InstructionalDocument::validate`]
/// enforces the constraints serde cannot express. The checked-in
/// `schemas/document.schema.json` is generated from this type with schemars and
/// kept in sync by `tests/document.rs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstructionalDocument {
    /// Always [`DOCUMENT_SCHEMA_VERSION`].
    pub schema_version: u32,
    /// Stable document ID, unique within the CPT release.
    pub document_id: String,
    /// Document template/revision version; at least 1.
    pub version: u32,
    /// Training objective; always `cpt`.
    pub objective: DocumentObjective,
    /// Dotted curriculum topic ID.
    pub topic: String,
    /// Lesson title shown at the top of the rendered document.
    pub title: String,
    /// What the learner should be able to do after the lesson.
    pub learning_objective: String,
    /// Prerequisite curriculum topic IDs.
    pub prerequisites: Vec<String>,
    /// Terms defined before the derivation.
    pub definitions: Vec<Definition>,
    /// Assumptions the derivation relies on.
    pub assumptions: Vec<String>,
    /// Domain restrictions under which the claims hold.
    pub domain_restrictions: Vec<String>,
    /// The problem statement the worked derivation solves.
    pub problem_statement: String,
    /// Public worked derivation steps with replayable claims.
    pub worked_steps: Vec<WorkedStep>,
    /// Final result and structured answer.
    pub final_result: FinalResult,
    /// Independent check shown to the reader.
    pub independent_check: IndependentCheck,
    /// Non-teaching metadata.
    pub metadata: DocumentMetadata,
    /// Independent verification evidence; absent on candidates and required
    /// for release.
    #[serde(
        default,
        deserialize_with = "deserialize_present",
        skip_serializing_if = "Option::is_none"
    )]
    pub verification: Option<DocumentVerification>,
}

// The schema allows `verification` to be absent but not `null`, matching Problem.
fn deserialize_present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

impl InstructionalDocument {
    /// Parse and validate a document from JSON.
    pub fn from_json(json: &str) -> Result<Self, SchemaError> {
        let document: Self = serde_json::from_str(json)?;
        document.validate()?;
        Ok(document)
    }

    /// Convert an already-decoded JSON value, then validate it.
    pub fn from_value(value: serde_json::Value) -> Result<Self, SchemaError> {
        let document: Self = serde_json::from_value(value)?;
        document.validate()?;
        Ok(document)
    }

    /// Check the schema constraints that the Rust types do not encode.
    pub fn validate(&self) -> Result<(), SchemaError> {
        if self.schema_version != DOCUMENT_SCHEMA_VERSION {
            return Err(invalid(
                "schema_version",
                format!(
                    "expected {DOCUMENT_SCHEMA_VERSION}, got {}",
                    self.schema_version
                ),
            ));
        }
        require_non_empty("document_id", &self.document_id)?;
        if self.version == 0 {
            return Err(invalid("version", "must be at least 1"));
        }
        if !is_valid_topic(&self.topic) {
            return Err(invalid(
                "topic",
                format!("{:?} is not a dotted [a-z0-9_] ID", self.topic),
            ));
        }
        require_non_empty("title", &self.title)?;
        require_non_empty("learning_objective", &self.learning_objective)?;
        validate_list("prerequisites", &self.prerequisites)?;
        for prerequisite in &self.prerequisites {
            if !is_valid_topic(prerequisite) {
                return Err(invalid(
                    "prerequisites",
                    format!("{prerequisite:?} is not a dotted [a-z0-9_] ID"),
                ));
            }
        }
        if self.definitions.is_empty() || self.definitions.len() > MAX_DOCUMENT_LIST {
            return Err(invalid(
                "definitions",
                format!("must have 1..={MAX_DOCUMENT_LIST} entries"),
            ));
        }
        for definition in &self.definitions {
            require_non_empty("definitions.term", &definition.term)?;
            require_non_empty("definitions.definition", &definition.definition)?;
        }
        if self.assumptions.is_empty() || self.assumptions.len() > MAX_DOCUMENT_LIST {
            return Err(invalid(
                "assumptions",
                format!("must have 1..={MAX_DOCUMENT_LIST} entries"),
            ));
        }
        for assumption in &self.assumptions {
            require_non_empty("assumptions", assumption)?;
        }
        if self.domain_restrictions.is_empty() || self.domain_restrictions.len() > MAX_DOCUMENT_LIST
        {
            return Err(invalid(
                "domain_restrictions",
                format!("must have 1..={MAX_DOCUMENT_LIST} entries"),
            ));
        }
        for restriction in &self.domain_restrictions {
            require_non_empty("domain_restrictions", restriction)?;
        }
        require_non_empty("problem_statement", &self.problem_statement)?;
        if self.worked_steps.is_empty() || self.worked_steps.len() > MAX_STEPS {
            return Err(invalid(
                "worked_steps",
                format!("must have 1..={MAX_STEPS} entries"),
            ));
        }
        for (index, step) in self.worked_steps.iter().enumerate() {
            require_non_empty("worked_steps.explanation", &step.explanation)?;
            validate_step(index, &step.claim)?;
        }
        require_non_empty("final_result.statement", &self.final_result.statement)?;
        require_non_empty(
            "independent_check.explanation",
            &self.independent_check.explanation,
        )?;
        require_non_empty("independent_check.method", &self.independent_check.method)?;
        self.validate_metadata()?;
        if let Some(verification) = &self.verification {
            self.validate_verification_shape(verification)?;
        }
        Ok(())
    }

    fn validate_metadata(&self) -> Result<(), SchemaError> {
        let generator = &self.metadata.generator;
        require_non_empty("metadata.generator.name", &generator.name)?;
        if generator.version == 0 {
            return Err(invalid("metadata.generator.version", "must be at least 1"));
        }
        require_non_empty(
            "metadata.generator.runtime_version",
            &generator.runtime_version,
        )?;
        if generator.seed > MAX_SEED {
            return Err(invalid(
                "metadata.generator.seed",
                format!("{} exceeds {MAX_SEED}", generator.seed),
            ));
        }
        let lineage = &self.metadata.lineage;
        require_non_empty("metadata.lineage.problem_id", &lineage.problem_id)?;
        require_non_empty(
            "metadata.lineage.problem_generator",
            &lineage.problem_generator,
        )?;
        if lineage.problem_generator_version == 0 {
            return Err(invalid(
                "metadata.lineage.problem_generator_version",
                "must be at least 1",
            ));
        }
        if lineage.problem_seed > MAX_SEED {
            return Err(invalid(
                "metadata.lineage.problem_seed",
                format!("{} exceeds {MAX_SEED}", lineage.problem_seed),
            ));
        }
        check_sha256(
            "metadata.lineage.source_problem_sha256",
            &lineage.source_problem_sha256,
        )?;
        require_non_empty("metadata.lineage.variant", &lineage.variant)?;
        let rights = &self.metadata.rights;
        require_non_empty("metadata.rights.source", &rights.source)?;
        require_non_empty("metadata.rights.rights_entry", &rights.rights_entry)?;
        Ok(())
    }

    fn validate_verification_shape(
        &self,
        verification: &DocumentVerification,
    ) -> Result<(), SchemaError> {
        require_non_empty("verification.method", &verification.method)?;
        require_non_empty("verification.verifier", &verification.verifier)?;
        require_non_empty(
            "verification.verifier_version",
            &verification.verifier_version,
        )?;
        require_non_empty(
            "verification.source_problem_id",
            &verification.source_problem_id,
        )?;
        check_sha256(
            "verification.source_problem_sha256",
            &verification.source_problem_sha256,
        )?;
        if verification.checks.is_empty() || verification.checks.len() > MAX_DOCUMENT_LIST {
            return Err(invalid(
                "verification.checks",
                format!("must have 1..={MAX_DOCUMENT_LIST} entries"),
            ));
        }
        for check in &verification.checks {
            require_non_empty("verification.checks.check", &check.check)?;
            require_non_empty("verification.checks.detail", &check.detail)?;
        }
        Ok(())
    }

    /// Validate the release contract: every required verification check must be
    /// present and pass, evidence must bind to this document's source problem,
    /// and training use must be permitted.
    pub fn validate_for_release(&self) -> Result<(), SchemaError> {
        self.validate()?;
        let Some(verification) = &self.verification else {
            return Err(invalid(
                "verification",
                "missing independent verification evidence",
            ));
        };
        if verification.method != self.independent_check.method {
            return Err(invalid(
                "verification.method",
                format!(
                    "evidence method {:?} does not match the independent check method {:?}",
                    verification.method, self.independent_check.method
                ),
            ));
        }
        if verification.source_problem_id != self.metadata.lineage.problem_id {
            return Err(invalid(
                "verification.source_problem_id",
                "evidence is bound to a different problem than the lineage",
            ));
        }
        if verification.source_problem_sha256 != self.metadata.lineage.source_problem_sha256 {
            return Err(invalid(
                "verification.source_problem_sha256",
                "evidence is bound to a different source problem digest than the lineage",
            ));
        }
        if verification.recomputed_answer != self.final_result.answer {
            return Err(invalid(
                "verification.recomputed_answer",
                "recomputed answer does not match the final result",
            ));
        }
        let mut seen = std::collections::BTreeSet::new();
        for check in &verification.checks {
            if !seen.insert(check.check.as_str()) {
                return Err(invalid(
                    "verification.checks",
                    format!("duplicate check {:?}", check.check),
                ));
            }
            if check.result != CheckResult::Pass {
                return Err(invalid(
                    "verification.checks",
                    format!("check {:?} did not pass", check.check),
                ));
            }
        }
        for required in REQUIRED_DOCUMENT_CHECKS {
            if !seen.contains(required) {
                return Err(invalid(
                    "verification.checks",
                    format!("missing required check {required:?}"),
                ));
            }
        }
        if !self.metadata.rights.training_allowed {
            return Err(invalid(
                "metadata.rights.training_allowed",
                "training use is not allowed for this source",
            ));
        }
        Ok(())
    }

    /// Render the standalone, model-visible Markdown lesson.
    ///
    /// Only teaching content is rendered: IDs, seeds, lineage, rights,
    /// generator/verifier revisions, verification checks and QA decisions stay
    /// out of the text and live in [`InstructionalDocument::metadata`] and
    /// [`InstructionalDocument::verification`].
    pub fn render(&self) -> String {
        let mut out = String::new();
        push_heading(&mut out, 1, &self.title);
        push_heading(&mut out, 2, "Learning objective");
        out.push_str(self.learning_objective.trim());
        out.push_str("\n\n");

        push_heading(&mut out, 2, "Prerequisites");
        if self.prerequisites.is_empty() {
            out.push_str("- None.\n\n");
        } else {
            for prerequisite in &self.prerequisites {
                out.push_str("- `");
                out.push_str(prerequisite);
                out.push_str("`\n");
            }
            out.push('\n');
        }

        push_heading(&mut out, 2, "Definitions");
        for definition in &self.definitions {
            out.push_str("- **");
            out.push_str(definition.term.trim());
            out.push_str(".** ");
            out.push_str(definition.definition.trim());
            out.push('\n');
        }
        out.push('\n');

        push_heading(&mut out, 2, "Assumptions");
        for assumption in &self.assumptions {
            out.push_str("- ");
            out.push_str(assumption.trim());
            out.push('\n');
        }
        out.push('\n');

        push_heading(&mut out, 2, "Domain restrictions");
        for restriction in &self.domain_restrictions {
            out.push_str("- ");
            out.push_str(restriction.trim());
            out.push('\n');
        }
        out.push('\n');

        push_heading(&mut out, 2, "Problem");
        out.push_str(self.problem_statement.trim());
        out.push_str("\n\n");

        push_heading(&mut out, 2, "Worked derivation");
        for (index, step) in self.worked_steps.iter().enumerate() {
            out.push_str(&format!("{}. ", index + 1));
            out.push_str(step.explanation.trim());
            out.push('\n');
        }
        out.push('\n');

        push_heading(&mut out, 2, "Final result");
        out.push_str(self.final_result.statement.trim());
        out.push_str("\n\n");

        push_heading(&mut out, 2, "Independent check");
        out.push_str(self.independent_check.explanation.trim());
        out.push('\n');
        out
    }
}

fn push_heading(out: &mut String, level: usize, title: &str) {
    for _ in 0..level {
        out.push('#');
    }
    out.push(' ');
    out.push_str(title.trim());
    out.push_str("\n\n");
}

fn require_non_empty(field: &'static str, value: &str) -> Result<(), SchemaError> {
    if value.trim().is_empty() {
        return Err(invalid(field, "must be non-empty"));
    }
    Ok(())
}

fn validate_list(field: &'static str, values: &[String]) -> Result<(), SchemaError> {
    if values.len() > MAX_DOCUMENT_LIST {
        return Err(invalid(
            field,
            format!("must have at most {MAX_DOCUMENT_LIST} entries"),
        ));
    }
    for value in values {
        require_non_empty(field, value)?;
    }
    Ok(())
}

fn check_sha256(field: &'static str, value: &str) -> Result<(), SchemaError> {
    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(invalid(field, "must be a 64-character hex SHA-256 digest"));
    }
    Ok(())
}

/// The JSON Schema for [`InstructionalDocument`], generated from the types above.
///
/// Post-processes the schema version constant, the dotted topic pattern and
/// the objective constant. Regenerate with
/// `cargo run -p tutor-schema --example print_document_schema`.
pub fn document_json_schema() -> serde_json::Value {
    let mut schema = serde_json::to_value(schemars::schema_for!(InstructionalDocument))
        .expect("generated schema serializes");
    let root = schema.as_object_mut().expect("schema is an object");
    root.insert(
        "$id".to_owned(),
        serde_json::Value::String(
            "https://github.com/rmems/AI-ML-SWE-synthetic-tutor/schemas/document.schema.json"
                .to_owned(),
        ),
    );
    root.insert(
        "description".to_owned(),
        serde_json::Value::String(
            "One continued-pretraining instructional document (schema_version 1). Mirrors              tutor_schema::InstructionalDocument; regenerate with              `cargo run -p tutor-schema --example print_document_schema`. The schema checks              shape; tutor_schema and tutor-cpt enforce the content and verification constraints."
                .to_owned(),
        ),
    );
    schema["properties"]["schema_version"] = serde_json::json!({
        "const": DOCUMENT_SCHEMA_VERSION
    });
    schema["properties"]["objective"] = serde_json::json!({
        "description": "Training objective; always cpt.",
        "const": "cpt"
    });
    schema["properties"]["topic"] = serde_json::json!({
        "description": "Dotted curriculum topic ID.",
        "type": "string",
        "pattern": "^[a-z0-9_]+(\\.[a-z0-9_]+)*$"
    });
    schema
}
