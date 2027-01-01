//! Independent document verification.
//!
//! A document is only releasable when it binds to a source problem that already
//! passed the problem verification pipeline, its source parameters reproduce
//! the claimed answer, and its public worked steps replay through
//! [`tutor_verify::verify`] — including every intermediate step, not only the
//! final value. Failures carry stable snake_case reason codes.

use std::fmt;

use sha2::{Digest, Sha256};
use tutor_schema::{
    CheckRecord, CheckResult, DocumentVerification, InstructionalDocument, Problem,
    REQUIRED_DOCUMENT_CHECKS,
};
use tutor_verify::{RUST_RECOMPUTE, ReasonCode, VERIFIER, VERIFIER_VERSION};

/// SHA-256 of the canonical compact JSON of a problem, including its
/// verification record.
pub fn problem_sha256(problem: &Problem) -> String {
    let canonical = serde_json::to_string(problem).expect("problem serializes");
    format!("{:x}", Sha256::digest(canonical.as_bytes()))
}

/// Why a document failed verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerificationFailure {
    /// Stable snake_case reason code.
    pub code: &'static str,
    /// Human-readable detail.
    pub detail: String,
}

impl VerificationFailure {
    fn new(code: &'static str, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
        }
    }
}

impl fmt::Display for VerificationFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.detail)
    }
}

impl std::error::Error for VerificationFailure {}

/// Verify a document against its source problem and attach fresh
/// machine-readable evidence.
///
/// If the document already carries evidence, that evidence must itself be
/// well-formed and passing; it is never trusted as a substitute for the checks
/// below and is replaced with freshly computed evidence on success.
///
/// # Errors
/// [`VerificationFailure`] with a stable reason code when the document is
/// schema-invalid, the source problem is unverified or does not match the
/// document's binding, rights do not permit training, an intermediate worked
/// step is invalid, or any answer differs.
pub fn verify_document(
    document: &InstructionalDocument,
    problem: &Problem,
) -> Result<InstructionalDocument, VerificationFailure> {
    document
        .validate()
        .map_err(|error| VerificationFailure::new("document_schema_invalid", error.to_string()))?;
    problem
        .validate()
        .map_err(|error| VerificationFailure::new("source_problem_invalid", error.to_string()))?;
    let Some(source_verification) = problem.verification.as_ref() else {
        return Err(VerificationFailure::new(
            "source_problem_unverified",
            format!(
                "problem {:?} carries no verification record",
                problem.problem_id
            ),
        ));
    };

    let sha = problem_sha256(problem);
    check_binding(document, problem, &sha)?;
    check_rights(document)?;
    if document.independent_check.method != RUST_RECOMPUTE {
        return Err(VerificationFailure::new(
            "invalid_independent_check",
            format!(
                "independent check method {:?} is not {RUST_RECOMPUTE:?}",
                document.independent_check.method
            ),
        ));
    }
    check_existing_evidence(document, problem, &sha)?;

    let mut candidate = problem.clone();
    candidate.steps = document
        .worked_steps
        .iter()
        .map(|step| step.claim.clone())
        .collect();
    candidate.verification = None;
    tutor_verify::verify(&candidate).map_err(|rejection| {
        let code = match rejection.code {
            ReasonCode::StepReplay => "faulty_intermediate_step",
            ReasonCode::AnswerMismatch => "answer_mismatch",
            ReasonCode::Overflow => "overflow",
            ReasonCode::SchemaInvalid => "document_schema_invalid",
            ReasonCode::UnknownParameterKind => "unsupported_problem_kind",
            ReasonCode::AlreadyVerified | ReasonCode::VerifierUnavailable => "verification_failed",
        };
        VerificationFailure::new(code, rejection.detail)
    })?;

    let checks = vec![
        CheckRecord {
            check: "source_verification".to_owned(),
            result: CheckResult::Pass,
            detail: format!(
                "source problem verified with {} by {} ({})",
                source_verification.method,
                source_verification.verifier,
                source_verification.verifier_version
            ),
        },
        CheckRecord {
            check: "source_problem_binding".to_owned(),
            result: CheckResult::Pass,
            detail: format!(
                "document binds to problem {:?} sha256 {sha}",
                problem.problem_id
            ),
        },
        CheckRecord {
            check: "step_replay".to_owned(),
            result: CheckResult::Pass,
            detail: format!(
                "{} worked steps replayed against the source parameters",
                document.worked_steps.len()
            ),
        },
        CheckRecord {
            check: "answer_recompute".to_owned(),
            result: CheckResult::Pass,
            detail: format!(
                "independent recompute produced {:?} and every step traced to a declared value",
                problem.answer
            ),
        },
        CheckRecord {
            check: "domain_bounds".to_owned(),
            result: CheckResult::Pass,
            detail: format!(
                "parameters fit degree <= {}, |coefficient| <= {}, |point| <= {}",
                problem.difficulty.max_degree,
                problem.difficulty.coefficient_bound,
                problem.difficulty.point_bound
            ),
        },
        CheckRecord {
            check: "rights_training".to_owned(),
            result: CheckResult::Pass,
            detail: format!(
                "source {:?} via rights entry {:?} permits training",
                document.metadata.rights.source, document.metadata.rights.rights_entry
            ),
        },
    ];

    let mut verified = document.clone();
    verified.verification = Some(DocumentVerification {
        method: RUST_RECOMPUTE.to_owned(),
        verifier: VERIFIER.to_owned(),
        verifier_version: VERIFIER_VERSION.to_owned(),
        source_problem_id: problem.problem_id.clone(),
        source_problem_sha256: sha,
        recomputed_answer: problem.answer.clone(),
        checks,
    });
    verified.validate_for_release().map_err(|error| {
        VerificationFailure::new("invalid_verification_evidence", error.to_string())
    })?;
    Ok(verified)
}

fn check_binding(
    document: &InstructionalDocument,
    problem: &Problem,
    sha: &str,
) -> Result<(), VerificationFailure> {
    if document.topic != problem.topic {
        return Err(VerificationFailure::new(
            "source_problem_mismatch",
            format!(
                "document topic {:?} differs from source topic {:?}",
                document.topic, problem.topic
            ),
        ));
    }
    if document.problem_statement != problem.statement {
        return Err(VerificationFailure::new(
            "source_problem_mismatch",
            "document problem statement differs from the source problem",
        ));
    }
    if document.final_result.answer != problem.answer {
        return Err(VerificationFailure::new(
            "answer_mismatch",
            format!(
                "final result states {:?} but the verified problem answer is {:?}",
                document.final_result.answer, problem.answer
            ),
        ));
    }
    let lineage = &document.metadata.lineage;
    let bound = lineage.problem_id == problem.problem_id
        && lineage.problem_generator == problem.generator.name
        && lineage.problem_generator_version == problem.generator.version
        && lineage.problem_seed == problem.generator.seed
        && lineage.source_problem_sha256 == sha;
    if !bound {
        return Err(VerificationFailure::new(
            "source_problem_mismatch",
            format!(
                "lineage does not match source problem {:?} (sha256 {sha})",
                problem.problem_id
            ),
        ));
    }
    Ok(())
}

fn check_rights(document: &InstructionalDocument) -> Result<(), VerificationFailure> {
    let rights = &document.metadata.rights;
    if !rights.training_allowed {
        return Err(VerificationFailure::new(
            "rights_not_allowed",
            format!(
                "rights entry {:?} does not permit training",
                rights.rights_entry
            ),
        ));
    }
    if rights.rights_entry == "none" {
        return Err(VerificationFailure::new(
            "rights_not_allowed",
            "a named rights-registry entry is required",
        ));
    }
    Ok(())
}

fn check_existing_evidence(
    document: &InstructionalDocument,
    problem: &Problem,
    sha: &str,
) -> Result<(), VerificationFailure> {
    let Some(evidence) = &document.verification else {
        return Ok(());
    };
    let fail = |detail: String| {
        Err(VerificationFailure::new(
            "invalid_verification_evidence",
            detail,
        ))
    };
    if evidence.method != RUST_RECOMPUTE
        || evidence.verifier != VERIFIER
        || evidence.verifier_version != VERIFIER_VERSION
    {
        return fail(format!(
            "attached evidence method {:?}/{:?}/{} is not {RUST_RECOMPUTE:?}/{VERIFIER:?}/{VERIFIER_VERSION}",
            evidence.method, evidence.verifier, evidence.verifier_version
        ));
    }
    if evidence.source_problem_id != problem.problem_id || evidence.source_problem_sha256 != sha {
        return fail("attached evidence is bound to a different source problem".to_owned());
    }
    if evidence.recomputed_answer != problem.answer {
        return fail(
            "attached evidence recomputed answer differs from the verified answer".to_owned(),
        );
    }
    if evidence.method != document.independent_check.method {
        return fail(
            "attached evidence method differs from the independent check method".to_owned(),
        );
    }
    let mut seen = std::collections::BTreeSet::new();
    for check in &evidence.checks {
        if check.result != CheckResult::Pass {
            return fail(format!("attached check {:?} did not pass", check.check));
        }
        if !seen.insert(check.check.as_str()) {
            return fail(format!("attached check {:?} is duplicated", check.check));
        }
    }
    for required in REQUIRED_DOCUMENT_CHECKS {
        if !seen.contains(required) {
            return fail(format!("attached evidence is missing check {required:?}"));
        }
    }
    Ok(())
}
