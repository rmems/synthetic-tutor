//! Procedural document template: turns a verified derivative problem into an
//! original, standalone worked lesson.
//!
//! No teacher model is involved. The generator is first-party procedural code
//! (rights registry entry `procedural`), and every numerical claim in the
//! lesson is copied from the verified source problem's replayable steps. The
//! arithmetic is checked again by [`crate::verify`] before export.

use thiserror::Error;
use tutor_schema::{
    Answer, Definition, DocumentGenerator, DocumentLineage, DocumentMetadata, DocumentObjective,
    DocumentRights, InstructionalDocument, Parameters, Problem, QaDecision, QaStatus, Step,
    WorkedStep,
};
use tutor_verify::RUST_RECOMPUTE;

use crate::{registry, verify::problem_sha256};

/// Name recorded in each document's generator metadata.
pub const GENERATOR_NAME: &str = "power_rule_worked_lesson";

/// Generation template version; bump whenever output for a seed changes.
pub const GENERATOR_VERSION: u32 = 1;

/// Representation variant recorded in document lineage.
pub const VARIANT: &str = "worked_document";

/// Rust compiler that built the generator, recorded as `runtime_version`.
pub const RUNTIME_VERSION: &str = env!("TUTOR_RUSTC_VERSION");

/// Why a problem could not be turned into a candidate document.
#[derive(Debug, Error)]
pub enum TemplateError {
    /// The source problem carries no independent verification record.
    #[error("source problem has no verification record")]
    SourceUnverified,
    /// The problem's topic is not in the curriculum registry.
    #[error("topic {0:?} is not in the curriculum registry")]
    UnknownTopic(String),
    /// The generated document failed its own schema validation.
    #[error("template produced an invalid document: {0}")]
    Invalid(String),
}

impl TemplateError {
    /// Stable snake_case reason code for rejection records.
    pub fn code(&self) -> &'static str {
        match self {
            Self::SourceUnverified => "source_problem_unverified",
            Self::UnknownTopic(_) => "unknown_topic",
            Self::Invalid(_) => "document_schema_invalid",
        }
    }
}

/// Build an unverified candidate document from a verified derivative problem.
///
/// The returned document has `verification: None`; the pipeline runs
/// [`crate::verify::verify_document`] to attach machine-readable evidence.
///
/// # Errors
/// [`TemplateError`] when the source problem is unverified, its topic is not
/// registered, or the rendered document fails schema validation.
pub fn generate_candidate(problem: &Problem) -> Result<InstructionalDocument, TemplateError> {
    if problem.verification.is_none() {
        return Err(TemplateError::SourceUnverified);
    }
    let prerequisites = registry::prerequisites(&problem.topic)
        .ok_or_else(|| TemplateError::UnknownTopic(problem.topic.clone()))?;
    let (title, learning_objective) = title_and_objective(&problem.parameters);
    let point = *problem.parameters.point();
    let Answer::Integer { value } = problem.answer.clone();
    let worked_steps = problem
        .steps
        .iter()
        .map(|step| WorkedStep {
            explanation: explain_step(step),
            claim: step.clone(),
        })
        .collect();
    let document = InstructionalDocument {
        schema_version: tutor_schema::DOCUMENT_SCHEMA_VERSION,
        document_id: format!("cpt:{}", problem.problem_id),
        version: GENERATOR_VERSION,
        objective: DocumentObjective::Cpt,
        topic: problem.topic.clone(),
        title: title.to_owned(),
        learning_objective: learning_objective.to_owned(),
        prerequisites,
        definitions: definitions(&problem.parameters),
        assumptions: vec![
            "All coefficients and evaluation points are integers.".to_owned(),
            "The derivative is taken term by term over the integers, with no division.".to_owned(),
        ],
        domain_restrictions: vec![
            format!(
                "Parameters stay within the declared difficulty bounds: degree <= {}, |coefficient| <= {}, |point| <= {}.",
                problem.difficulty.max_degree,
                problem.difficulty.coefficient_bound,
                problem.difficulty.point_bound
            ),
            "All arithmetic is exact and must not overflow signed 64-bit integers.".to_owned(),
        ],
        problem_statement: problem.statement.clone(),
        worked_steps,
        final_result: tutor_schema::FinalResult {
            statement: format!("Therefore f'({point}) = {value}."),
            answer: problem.answer.clone(),
        },
        independent_check: tutor_schema::IndependentCheck {
            explanation: format!(
                "Independent check: recompute f'({point}) directly from the polynomial coefficients with a separate exact evaluation. The result is {value}, matching the final result above."
            ),
            method: RUST_RECOMPUTE.to_owned(),
        },
        metadata: DocumentMetadata {
            generator: DocumentGenerator {
                name: GENERATOR_NAME.to_owned(),
                version: GENERATOR_VERSION,
                runtime_version: RUNTIME_VERSION.to_owned(),
                seed: problem.generator.seed,
            },
            lineage: DocumentLineage {
                problem_id: problem.problem_id.clone(),
                problem_generator: problem.generator.name.clone(),
                problem_generator_version: problem.generator.version,
                problem_seed: problem.generator.seed,
                source_problem_sha256: problem_sha256(problem),
                variant: VARIANT.to_owned(),
            },
            rights: DocumentRights {
                source: "procedural".to_owned(),
                rights_entry: "procedural".to_owned(),
                training_allowed: true,
                redistribution_allowed: true,
            },
            qa: QaDecision {
                status: QaStatus::Unreviewed,
                note: None,
            },
        },
        verification: None,
    };
    document
        .validate()
        .map_err(|error| TemplateError::Invalid(error.to_string()))?;
    Ok(document)
}

fn title_and_objective(parameters: &Parameters) -> (&'static str, &'static str) {
    match parameters {
        Parameters::PolynomialDerivativeAtPoint { .. }
        | Parameters::BinomialDerivativeAtPoint { .. } => (
            "Differentiating a polynomial with the power rule",
            "Apply the power rule term by term to differentiate an integer polynomial and evaluate the derivative at a point.",
        ),
        Parameters::ProductRuleAtPoint { .. } => (
            "Using the product rule at a point",
            "Differentiate a product of integer polynomials with the product rule and evaluate the derivative at a point.",
        ),
        Parameters::ChainRuleAtPoint { .. } => (
            "Using the chain rule at a point",
            "Differentiate a composition of integer polynomials with the chain rule and evaluate the derivative at a point.",
        ),
    }
}

fn definitions(parameters: &Parameters) -> Vec<Definition> {
    let power_rule = Definition {
        term: "Power rule".to_owned(),
        definition: "For a nonnegative integer n and constant a, d/dx (a x^n) = a n x^(n-1). The derivative of a constant is 0.".to_owned(),
    };
    let at_point = Definition {
        term: "Derivative at a point".to_owned(),
        definition: "f'(c) is the value of the derivative function f'(x) at x = c.".to_owned(),
    };
    match parameters {
        Parameters::PolynomialDerivativeAtPoint { .. }
        | Parameters::BinomialDerivativeAtPoint { .. } => vec![power_rule, at_point],
        Parameters::ProductRuleAtPoint { .. } => vec![
            Definition {
                term: "Product rule".to_owned(),
                definition: "For polynomials p and q, (p q)' = p' q + p q'.".to_owned(),
            },
            power_rule,
            at_point,
        ],
        Parameters::ChainRuleAtPoint { .. } => vec![
            Definition {
                term: "Chain rule".to_owned(),
                definition: "For polynomials outer and inner, (outer(inner(x)))' = outer'(inner(x)) * inner'(x).".to_owned(),
            },
            power_rule,
            at_point,
        ],
    }
}

/// Public explanation for one replayable step.
pub fn explain_step(step: &Step) -> String {
    match step {
        Step::DifferentiatePolynomial { input, output } => format!(
            "Differentiate term by term with the power rule: d/dx({}) = {}.",
            format_polynomial(input),
            format_polynomial(output)
        ),
        Step::EvaluatePolynomial {
            coefficients,
            point,
            value,
        } => format!(
            "Evaluate {} at x = {point}: the value is {value}.",
            format_polynomial(coefficients)
        ),
        Step::Multiply { factors, value } => {
            format!(
                "Multiply the factors {}: the product is {value}.",
                format_operands(factors, "*")
            )
        }
        Step::Add { addends, value } => {
            format!(
                "Add the terms {}: the sum is {value}.",
                format_operands(addends, "+")
            )
        }
    }
}

fn format_operands(values: &[i64], operator: &str) -> String {
    values
        .iter()
        .map(|value| {
            if *value < 0 {
                format!("({value})")
            } else {
                value.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(&format!(" {operator} "))
}

/// Render polynomial coefficients in ascending power order as human-readable
/// text, e.g. `[0, 1, 0, 2]` -> `2x^3 + x`.
pub fn format_polynomial(coefficients: &[i64]) -> String {
    let mut out = String::new();
    let mut first = true;
    for (power, coefficient) in coefficients.iter().enumerate().rev() {
        let coefficient = *coefficient;
        if coefficient == 0 {
            continue;
        }
        let magnitude = coefficient.unsigned_abs();
        let term = match power {
            0 => magnitude.to_string(),
            1 if magnitude == 1 => "x".to_owned(),
            1 => format!("{magnitude}x"),
            _ if magnitude == 1 => format!("x^{power}"),
            _ => format!("{magnitude}x^{power}"),
        };
        if first {
            if coefficient < 0 {
                out.push('-');
            }
            out.push_str(&term);
            first = false;
        } else if coefficient < 0 {
            out.push_str(" - ");
            out.push_str(&term);
        } else {
            out.push_str(" + ");
            out.push_str(&term);
        }
    }
    if out.is_empty() { "0".to_owned() } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_polynomials() {
        assert_eq!(format_polynomial(&[0, 1, 0, 2]), "2x^3 + x");
        assert_eq!(format_polynomial(&[5, -2, 3]), "3x^2 - 2x + 5");
        assert_eq!(format_polynomial(&[0, 0, 0, -1]), "-x^3");
        assert_eq!(format_polynomial(&[0]), "0");
        assert_eq!(format_polynomial(&[-4]), "-4");
    }
}
