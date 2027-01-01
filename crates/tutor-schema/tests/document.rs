//! Keeps `tutor_schema::InstructionalDocument`, the generated
//! `schemas/document.schema.json`, validation and rendering in line.

use serde_json::{Value, json};
use tutor_schema::{
    DOCUMENT_SCHEMA_VERSION, DocumentObjective, InstructionalDocument, REQUIRED_DOCUMENT_CHECKS,
    SchemaError, document_json_schema,
};

const COMMITTED_SCHEMA: &str = include_str!("../../../schemas/document.schema.json");

fn valid_document() -> Value {
    json!({
        "schema_version": DOCUMENT_SCHEMA_VERSION,
        "document_id": "cpt:polynomial_derivative_at_point/v1/seed-7",
        "version": 1,
        "objective": "cpt",
        "topic": "calculus.derivatives.power_rule",
        "title": "Differentiating a polynomial with the power rule",
        "learning_objective": "Apply the power rule term by term and evaluate the derivative at a point.",
        "prerequisites": ["calculus.derivatives.definition", "algebra.exponent_rules"],
        "definitions": [
            {"term": "Power rule", "definition": "d/dx (a x^n) = a n x^(n-1) for a nonnegative integer n; the derivative of a constant is 0."},
            {"term": "Derivative at a point", "definition": "f'(c) is the value of f'(x) at x = c."}
        ],
        "assumptions": ["All coefficients and evaluation points are integers."],
        "domain_restrictions": [
            "Parameters stay within the declared difficulty bounds.",
            "All arithmetic is exact and must not overflow signed 64-bit integers."
        ],
        "problem_statement": "Let f(x) = 3x^2 - 2x + 5. Compute f'(2).",
        "worked_steps": [
            {
                "explanation": "Differentiate term by term with the power rule: d/dx(3x^2 - 2x + 5) = 6x - 2.",
                "claim": {"kind": "differentiate_polynomial", "input": [5, -2, 3], "output": [-2, 6]}
            },
            {
                "explanation": "Evaluate 6x - 2 at x = 2: the value is 10.",
                "claim": {"kind": "evaluate_polynomial", "coefficients": [-2, 6], "point": 2, "value": 10}
            }
        ],
        "final_result": {"statement": "Therefore f'(2) = 10.", "answer": {"kind": "integer", "value": 10}},
        "independent_check": {
            "explanation": "Recompute f'(2) directly from the coefficients; the result is 10.",
            "method": "rust_recompute_steps_replay"
        },
        "metadata": {
            "generator": {
                "name": "power_rule_worked_lesson",
                "version": 1,
                "runtime_version": "rustc 1.99.1",
                "seed": 7
            },
            "lineage": {
                "problem_id": "polynomial_derivative_at_point/v1/seed-7",
                "problem_generator": "polynomial_derivative_at_point",
                "problem_generator_version": 1,
                "problem_seed": 7,
                "source_problem_sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                "variant": "worked_document"
            },
            "rights": {
                "source": "procedural",
                "rights_entry": "procedural",
                "training_allowed": true,
                "redistribution_allowed": true
            },
            "qa": {"status": "unreviewed"}
        },
        "verification": {
            "method": "rust_recompute_steps_replay",
            "verifier": "tutor-verify",
            "verifier_version": "0.1.0",
            "source_problem_id": "polynomial_derivative_at_point/v1/seed-7",
            "source_problem_sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            "recomputed_answer": {"kind": "integer", "value": 10},
            "checks": REQUIRED_DOCUMENT_CHECKS.iter().map(|check| {
                json!({"check": check, "result": "pass", "detail": "fixture check"})
            }).collect::<Vec<_>>()
        }
    })
}

fn reject(mutate: impl FnOnce(&mut Value)) -> SchemaError {
    let mut value = valid_document();
    mutate(&mut value);
    InstructionalDocument::from_value(value).expect_err("mutated document must be rejected")
}

#[test]
fn committed_schema_matches_generated() {
    let committed: Value =
        serde_json::from_str(COMMITTED_SCHEMA).expect("document.schema.json is valid JSON");
    assert_eq!(committed, document_json_schema());
}

#[test]
fn valid_document_round_trips_and_passes_release_validation() {
    let value = valid_document();
    let schema: Value = serde_json::from_str(COMMITTED_SCHEMA).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    assert!(validator.is_valid(&value), "schema accepts the fixture");
    let document = InstructionalDocument::from_value(value.clone()).expect("valid document");
    assert_eq!(document.objective, DocumentObjective::Cpt);
    assert_eq!(
        serde_json::to_value(&document).unwrap(),
        value,
        "round-trips without changing fields"
    );
    document.validate_for_release().expect("release-valid");
}

#[test]
fn candidate_without_evidence_fails_release_validation() {
    let mut value = valid_document();
    value.as_object_mut().unwrap().remove("verification");
    let document = InstructionalDocument::from_value(value).expect("candidate shape is valid");
    let error = document
        .validate_for_release()
        .expect_err("missing evidence must fail");
    assert_eq!(error.code(), "schema_constraint");
    assert!(error.to_string().contains("verification"));
}

#[test]
fn failed_or_missing_check_fails_release_validation() {
    let mut failed = valid_document();
    failed["verification"]["checks"][0]["result"] = json!("fail");
    let document = InstructionalDocument::from_value(failed).unwrap();
    assert!(document.validate_for_release().is_err());

    let mut missing = valid_document();
    missing["verification"]["checks"] = json!([
        {"check": "step_replay", "result": "pass", "detail": "fixture"}
    ]);
    let document = InstructionalDocument::from_value(missing).unwrap();
    assert!(document.validate_for_release().is_err());

    let mut duplicate = valid_document();
    duplicate["verification"]["checks"]
        .as_array_mut()
        .unwrap()
        .push(json!({"check": "step_replay", "result": "pass", "detail": "again"}));
    let document = InstructionalDocument::from_value(duplicate).unwrap();
    assert!(document.validate_for_release().is_err());
}

#[test]
fn rights_and_answer_must_match_for_release() {
    let mut value = valid_document();
    value["metadata"]["rights"]["training_allowed"] = json!(false);
    let document = InstructionalDocument::from_value(value).unwrap();
    assert!(document.validate_for_release().is_err());

    let mut value = valid_document();
    value["verification"]["recomputed_answer"]["value"] = json!(11);
    let document = InstructionalDocument::from_value(value).unwrap();
    assert!(document.validate_for_release().is_err());
}

#[test]
fn dialogue_shaped_and_unknown_fields_are_rejected() {
    let mut value = valid_document();
    value["messages"] = json!([{"role": "user", "content": "hi"}]);
    assert_eq!(reject(|v| *v = value).code(), "schema_shape");

    let mut turns = valid_document();
    turns["turns"] = json!([]);
    assert_eq!(reject(|v| *v = turns).code(), "schema_shape");

    assert_eq!(reject(|v| v["extra"] = json!(true)).code(), "schema_shape");
    assert_eq!(
        reject(|v| v["metadata"]["extra"] = json!(1)).code(),
        "schema_shape"
    );
}

#[test]
fn invalid_fields_are_rejected() {
    assert_eq!(
        reject(|v| v["topic"] = json!("Not A Topic")).code(),
        "schema_constraint"
    );
    assert_eq!(
        reject(|v| v["version"] = json!(0)).code(),
        "schema_constraint"
    );
    assert_eq!(
        reject(|v| v["worked_steps"] = json!([])).code(),
        "schema_constraint"
    );
    assert_eq!(
        reject(|v| v["domain_restrictions"] = json!([])).code(),
        "schema_constraint"
    );
    assert_eq!(
        reject(|v| v["metadata"]["lineage"]["source_problem_sha256"] = json!("short")).code(),
        "schema_constraint"
    );
    let mut value = valid_document();
    value["verification"]["method"] = json!("different_method");
    let document = InstructionalDocument::from_value(value).expect("shape is valid");
    assert!(
        document.validate_for_release().is_err(),
        "evidence method must match the independent check method"
    );
}

#[test]
fn render_contains_teaching_sections_and_no_metadata() {
    let document = InstructionalDocument::from_value(valid_document()).unwrap();
    let text = document.render();
    for heading in [
        "# Differentiating a polynomial with the power rule",
        "## Learning objective",
        "## Prerequisites",
        "## Definitions",
        "## Assumptions",
        "## Domain restrictions",
        "## Problem",
        "## Worked derivation",
        "## Final result",
        "## Independent check",
    ] {
        assert!(text.contains(heading), "missing {heading}");
    }
    assert!(text.contains("Therefore f'(2) = 10."));
    for metadata in [
        &document.document_id,
        "polynomial_derivative_at_point/v1/seed-7",
        "power_rule_worked_lesson",
        "procedural",
        "rust_recompute_steps_replay",
        "0123456789abcdef",
        "unreviewed",
    ] {
        assert!(
            !text.contains(metadata),
            "rendered lesson leaked metadata {metadata:?}"
        );
    }
    assert_eq!(text, document.render(), "rendering is deterministic");
}
