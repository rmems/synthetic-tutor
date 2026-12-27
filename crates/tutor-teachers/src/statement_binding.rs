//! Read-only statement binding for the two rehearsed derivative templates.

use tutor_generate::student::format_polynomial;
use tutor_schema::{GeneratorLanguage, Parameters, Problem};

/// Result of comparing a displayed statement to a specific task-pack problem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatementBinding {
    /// The statement renders the verified parameters and point, the answer
    /// agrees, and arithmetic replay passes. This does not certify a derivation.
    Bound,
    /// The supported statement requests a numerically different point.
    DifferentPoint,
    /// The problem, identity, or statement falls outside the checked contract.
    Unverified,
}

/// Check a statement against the problem embedded in a known local task pack.
///
/// This independently replays the stored answer and steps for the supported
/// Julia-origin v1 families. Replay checks arithmetic and answer agreement
/// without proving the steps derive the answer. Only the evaluation token may use a different
/// decimal spelling. The original task-pack byte identity is a separate check.
pub fn audit_pilot_statement(
    problem: &Problem,
    problem_id: &str,
    statement: &str,
) -> StatementBinding {
    let Some(prefix) = verified_statement_prefix(problem, problem_id) else {
        return StatementBinding::Unverified;
    };
    let expected = *problem.parameters.point();
    if compare_point(&problem.statement, &prefix, expected) != StatementBinding::Bound {
        return StatementBinding::Unverified;
    }
    compare_point(statement, &prefix, expected)
}

fn verified_statement_prefix(problem: &Problem, problem_id: &str) -> Option<String> {
    let (family, formula, p, q) = match &problem.parameters {
        Parameters::ProductRuleAtPoint { p, q, .. } => ("product_rule", "p(x)·q(x)", p, q),
        Parameters::ChainRuleAtPoint { outer, inner, .. } => {
            ("chain_rule", "p(q(x))", outer, inner)
        }
        _ => return None,
    };
    if !matches_identity(problem, problem_id, family) {
        return None;
    }
    let mut candidate = problem.clone();
    let evidence = candidate.verification.take()?;
    let replayed = tutor_verify::verify(&candidate).ok()?;
    if replayed.verification.as_ref() != Some(&evidence) {
        return None;
    }
    Some(format!(
        "Let p(x) = {} and q(x) = {}. If h(x) = {formula}, compute h'(",
        format_polynomial(p),
        format_polynomial(q)
    ))
}

fn matches_identity(problem: &Problem, problem_id: &str, family: &str) -> bool {
    let generator = &problem.generator;
    generator.language == GeneratorLanguage::Julia
        && generator.version == 1
        && generator.name == format!("{family}_at_point")
        && problem.topic == format!("calculus.derivatives.{family}")
        && problem_id == problem.problem_id
        && problem_id == format!("{family}_at_point/v1/seed-{}", generator.seed)
}

fn compare_point(statement: &str, prefix: &str, expected: i64) -> StatementBinding {
    let equal = statement
        .strip_prefix(prefix)
        .and_then(|tail| tail.strip_suffix(")."))
        .and_then(|point| decimal_equals_integer(point, expected));
    match equal {
        Some(true) => StatementBinding::Bound,
        Some(false) => StatementBinding::DifferentPoint,
        None => StatementBinding::Unverified,
    }
}

fn decimal_equals_integer(decimal: &str, expected: i64) -> Option<bool> {
    if decimal.len() > 32 {
        return None;
    }
    let (negative, unsigned) = match decimal.as_bytes().first()? {
        b'-' => (true, &decimal[1..]),
        b'+' => (false, &decimal[1..]),
        _ => (false, decimal),
    };
    let (whole, fraction) = decimal_digits(unsigned)?;
    if fraction.bytes().any(|byte| byte != b'0') {
        return Some(false);
    }
    let magnitude = whole.trim_start_matches('0');
    if magnitude.is_empty() {
        return Some(expected == 0);
    }
    let expected_magnitude = expected.unsigned_abs().to_string();
    Some((negative, magnitude) == (expected.is_negative(), expected_magnitude.as_str()))
}

fn decimal_digits(unsigned: &str) -> Option<(&str, &str)> {
    let (whole, fraction) = match unsigned.split_once('.') {
        Some((whole, fraction)) if !fraction.is_empty() => (whole, fraction),
        None if !unsigned.is_empty() => (unsigned, ""),
        _ => return None,
    };
    whole
        .bytes()
        .chain(fraction.bytes())
        .all(|byte| byte.is_ascii_digit())
        .then_some((whole, fraction))
}
