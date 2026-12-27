//! A read-only typed overlap check for a local derivative pilot task pack.

use std::path::Path;

use serde::{Serialize, de::DeserializeOwned};
use serde_json::value::RawValue;
use tutor_schema::{Parameters, Problem, Role};

use super::{VERSION, pack::TaskPack};
use crate::{Error, StatementBinding, audit_pilot_statement, handoff::read};

/// The outcome of the typed held-out check. Production admission is separate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PilotAdmission {
    /// A verified held-out ID or typed problem matches the candidate.
    HeldOutOverlap,
    /// The task pack, displayed prompt or reference set could not be verified.
    Unverified,
    /// No match was found within the supplied verified typed references.
    NoTypedOverlap,
}

/// Compare an original local task pack against a JSON array of verified held-out problems.
///
/// This read-only preflight does not replace corpus decontamination, artifact
/// provenance checks, rights clearance or release admission.
///
/// # Errors
///
/// Returns an error if either input cannot be read within the handoff size limit.
pub fn check_pilot_admission(
    task_pack: &Path,
    heldout_problems: &Path,
) -> Result<PilotAdmission, Error> {
    let raw_pack = read(task_pack)?;
    let references = read(heldout_problems)?;
    let (Some(pack), Ok(references)) = (
        parse_object::<TaskPack>(&raw_pack),
        serde_json::from_str::<Vec<&RawValue>>(&references),
    ) else {
        return Ok(PilotAdmission::Unverified);
    };

    let schema = serde_json::from_str(include_str!("../../../../schemas/problem.schema.json"))?;
    let validator = jsonschema::validator_for(&schema)?;
    // The typed decode catches duplicate fields, but can accept positional structs.
    let original: serde_json::Value = serde_json::from_str(&raw_pack)?;
    if !original
        .get("problem")
        .is_some_and(|problem| validator.is_valid(problem))
    {
        return Ok(PilotAdmission::Unverified);
    }
    let dialogue_validator = jsonschema::validator_for(&tutor_schema::dialogue_json_schema())?;
    if !dialogue_validator.is_valid(&original["dialogue"]) {
        return Ok(PilotAdmission::Unverified);
    }
    Ok(compare(&pack, &references, &validator))
}

fn parse_object<T: DeserializeOwned>(input: &str) -> Option<T> {
    if !input.trim_start().starts_with('{') {
        return None;
    }
    serde_json::from_str(input).ok()
}

fn bound_reference(raw: &RawValue, validator: &jsonschema::Validator) -> Option<Problem> {
    let problem: Problem = parse_object(raw.get())?;
    // Check the original shape after strict decoding, which rejects duplicate keys.
    let value = serde_json::from_str(raw.get()).ok()?;
    if !validator.is_valid(&value) {
        return None;
    }
    (audit_pilot_statement(&problem, &problem.problem_id, &problem.statement)
        == StatementBinding::Bound)
        .then_some(problem)
}

fn compare(
    pack: &TaskPack,
    references: &[&RawValue],
    validator: &jsonschema::Validator,
) -> PilotAdmission {
    if !candidate_is_bound(pack) || references.is_empty() {
        return PilotAdmission::Unverified;
    }

    let mut unverified_reference = false;
    for raw in references {
        let Some(held) = bound_reference(raw, validator) else {
            unverified_reference = true;
            continue;
        };
        if held.problem_id == pack.problem.problem_id
            || same_parameters(&held.parameters, &pack.problem.parameters)
        {
            return PilotAdmission::HeldOutOverlap;
        }
    }

    if unverified_reference {
        PilotAdmission::Unverified
    } else {
        PilotAdmission::NoTypedOverlap
    }
}

fn candidate_is_bound(pack: &TaskPack) -> bool {
    if pack.version != VERSION || pack.dialogue.topic != pack.problem.topic {
        return false;
    }

    // The simulator writes the displayed problem before the initial attempt.
    let statement = pack
        .dialogue
        .turns
        .iter()
        .find(|turn| turn.role == Role::Student)
        .and_then(|turn| turn.content.split_once("\n\nMy attempt: "))
        .map(|(statement, _)| statement);
    pack.dialogue.validate().is_ok()
        && statement.is_some_and(|statement| {
            audit_pilot_statement(&pack.problem, &pack.dialogue.problem_id, statement)
                == StatementBinding::Bound
        })
}

fn same_parameters(held: &Parameters, candidate: &Parameters) -> bool {
    if held == candidate {
        return true;
    }
    match (held, candidate) {
        (
            Parameters::ProductRuleAtPoint { p, q, point },
            Parameters::ProductRuleAtPoint {
                p: other_p,
                q: other_q,
                point: other_point,
            },
        ) => point == other_point && p == other_q && q == other_p,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn factor_order_is_ignored_for_products_and_preserved_for_compositions() {
        let product = Parameters::ProductRuleAtPoint {
            p: vec![1, 2],
            q: vec![3, 4],
            point: 1,
        };
        let swapped_product = Parameters::ProductRuleAtPoint {
            p: vec![3, 4],
            q: vec![1, 2],
            point: 1,
        };
        let chain = Parameters::ChainRuleAtPoint {
            outer: vec![1, 2],
            inner: vec![3, 4],
            point: 1,
        };
        let swapped_chain = Parameters::ChainRuleAtPoint {
            outer: vec![3, 4],
            inner: vec![1, 2],
            point: 1,
        };
        assert!(same_parameters(&product, &swapped_product));
        assert!(!same_parameters(&chain, &swapped_chain));
        assert!(!same_parameters(&chain, &product));
    }
}
