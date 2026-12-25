//! Original integer derivative fixtures for the read-only task-pack audit.

use serde_json::{Value, json};
use tutor_schema::{Answer, Problem};
use tutor_teachers::{StatementBinding, audit_pilot_statement};

const CHAIN: &str = "Let p(x) = x^2 and q(x) = x + 3. If h(x) = p(q(x)), compute h'(-1).";
const PRODUCT: &str = "Let p(x) = x + 2 and q(x) = 2x - 1. If h(x) = p(x)·q(x), compute h'(1).";

fn verified_fixture(family: &str, seed: u64, statement: &str, mut data: Value) -> Problem {
    let name = format!("{family}_at_point");
    data["schema_version"] = json!(1);
    data["problem_id"] = json!(format!("{name}/v1/seed-{seed}"));
    data["topic"] = json!(format!("calculus.derivatives.{family}"));
    data["generator"] = json!({
        "name": name,
        "version": 1,
        "language": "julia",
        "runtime_version": "invented-fixture",
        "seed": seed
    });
    data["statement"] = json!(statement);
    data["misconception_ids"] = json!([format!("derivatives.{family}")]);
    let problem = Problem::from_value(data).unwrap();
    tutor_verify::verify(&problem).unwrap()
}

fn chain() -> Problem {
    verified_fixture(
        "chain_rule",
        1107,
        CHAIN,
        json!({
            "parameters": {"kind":"chain_rule_at_point", "outer":[0,0,1], "inner":[3,1], "point":-1},
            "difficulty":{"max_degree":2, "coefficient_bound":3, "point_bound":1},
            "answer":{"kind":"integer","value":4},
            "steps":[
                {"kind":"evaluate_polynomial","coefficients":[3,1],"point":-1,"value":2},
                {"kind":"differentiate_polynomial","input":[0,0,1],"output":[0,2]},
                {"kind":"differentiate_polynomial","input":[3,1],"output":[1]},
                {"kind":"evaluate_polynomial","coefficients":[0,2],"point":2,"value":4},
                {"kind":"evaluate_polynomial","coefficients":[1],"point":-1,"value":1},
                {"kind":"multiply","factors":[4,1],"value":4}
            ]
        }),
    )
}

fn product() -> Problem {
    verified_fixture(
        "product_rule",
        1108,
        PRODUCT,
        json!({
            "parameters": {"kind":"product_rule_at_point", "p":[2,1], "q":[-1,2], "point":1},
            "difficulty":{"max_degree":1, "coefficient_bound":2, "point_bound":1},
            "answer":{"kind":"integer","value":7},
            "steps":[
                {"kind":"differentiate_polynomial","input":[2,1],"output":[1]},
                {"kind":"differentiate_polynomial","input":[-1,2],"output":[2]},
                {"kind":"evaluate_polynomial","coefficients":[2,1],"point":1,"value":3},
                {"kind":"evaluate_polynomial","coefficients":[-1,2],"point":1,"value":1},
                {"kind":"evaluate_polynomial","coefficients":[1],"point":1,"value":1},
                {"kind":"evaluate_polynomial","coefficients":[2],"point":1,"value":2},
                {"kind":"multiply","factors":[1,1],"value":1},
                {"kind":"multiply","factors":[3,2],"value":6},
                {"kind":"add","addends":[1,6],"value":7}
            ]
        }),
    )
}

#[test]
fn equivalent_decimal_spelling_binds_but_changed_point_does_not() {
    for (problem, literal, equivalent, changed) in [
        (chain(), "(-1)", "(-001.000)", "(-.1)"),
        (product(), "(1)", "(+01.00)", "(.1)"),
    ] {
        for statement in [
            &problem.statement,
            &problem.statement.replace(literal, equivalent),
        ] {
            assert_eq!(
                audit_pilot_statement(&problem, &problem.problem_id, statement),
                StatementBinding::Bound
            );
        }
        let statement = problem.statement.replace(literal, changed);
        assert_eq!(
            audit_pilot_statement(&problem, &problem.problem_id, &statement),
            StatementBinding::DifferentPoint
        );
    }
}

#[test]
fn ambiguous_formula_and_numeric_syntax_stay_unverified() {
    let problem = product();
    for statement in [
        PRODUCT.replace("p(x)·q(x)", "p(x)q(x)"),
        PRODUCT.replace("p(x)·q(x)", "p(x)[q(x)]"),
        PRODUCT.replace("(1)", "(1e0)"),
        PRODUCT.replace("(1)", "((1))"),
        format!("{PRODUCT} [1]"),
    ] {
        assert_eq!(
            audit_pilot_statement(&problem, &problem.problem_id, &statement),
            StatementBinding::Unverified
        );
    }
}

#[test]
fn wrong_identity_or_unverified_problem_cannot_bind() {
    let mut problem = product();
    assert_eq!(
        audit_pilot_statement(&problem, "product_rule_at_point/v1/seed-7", PRODUCT),
        StatementBinding::Unverified
    );
    problem.generator.seed = 7;
    assert_eq!(
        audit_pilot_statement(&problem, &problem.problem_id, PRODUCT),
        StatementBinding::Unverified
    );
    let mut problem = chain();
    problem.verification = None;
    assert_eq!(
        audit_pilot_statement(&problem, &problem.problem_id, CHAIN),
        StatementBinding::Unverified
    );
}

#[test]
fn a_verification_stamp_cannot_cover_changed_math_or_display() {
    let mut problem = chain();
    problem.answer = Answer::Integer { value: 5 };
    assert_eq!(
        audit_pilot_statement(&problem, &problem.problem_id, CHAIN),
        StatementBinding::Unverified
    );
    let mut problem = chain();
    problem.statement = CHAIN.replace("x + 3", "x + 4");
    assert_eq!(
        audit_pilot_statement(&problem, &problem.problem_id, CHAIN),
        StatementBinding::Unverified
    );
}

#[test]
fn binding_does_not_certify_a_complete_derivation() {
    let mut problem = chain();
    // For h(x) = (x + 3)^2, both h(-1) and h'(-1) are 4. These steps
    // compute h(-1) and never use p'(x) to derive the requested value.
    problem.steps = serde_json::from_value(json!([
        {"kind":"evaluate_polynomial","coefficients":[3,1],"point":-1,"value":2},
        {"kind":"differentiate_polynomial","input":[0,0,1],"output":[0,2]},
        {"kind":"evaluate_polynomial","coefficients":[0,0,1],"point":2,"value":4}
    ]))
    .unwrap();

    assert_eq!(
        audit_pilot_statement(&problem, &problem.problem_id, CHAIN),
        StatementBinding::Bound
    );
}
