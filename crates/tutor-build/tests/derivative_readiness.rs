//! Offline regression for the frozen pilot corpus and the existing admission gate.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use tutor_build::{checks::CheckedRow, decontam, dedup};
use tutor_schema::{DialogueRow, Problem};

const CORPUS: &str = include_str!("../../../evals/heldout/derivative-readiness-v1.jsonl");
const SHA256: &str = "9bef866c1128c80c34b4505ad4e88269ee82454e432bde1686261144ed245766";

#[test]
fn frozen_derivative_pilot_loads_with_its_pinned_hash() {
    assert_eq!(format!("{:x}", Sha256::digest(CORPUS)), SHA256);
    assert_eq!(load_corpus().items.len(), 6);
}

#[test]
fn exact_frozen_statement_is_held_out_under_another_problem_id() {
    let frozen: serde_json::Value = serde_json::from_str(CORPUS.lines().next().unwrap()).unwrap();
    let mut row = DialogueRow::from_json(include_str!(
        "../../../datasets/gold/gold-confirmation.json"
    ))
    .unwrap();
    let mut problem: Problem = serde_json::from_str(include_str!(
        "../../tutor-schema/tests/fixtures/problem.json"
    ))
    .unwrap();

    // Exercise the statement gate directly. This is not a verified problem
    // or assembled dialogue for the held-out prompt.
    row.problem_id = "readiness-probe/renamed".into();
    problem.problem_id.clone_from(&row.problem_id);
    problem.statement = frozen["statement"].as_str().unwrap().into();
    let probe = dedup::fingerprinted(CheckedRow {
        file: PathBuf::from("invented-readiness-probe.json"),
        line: None,
        row,
        raw: serde_json::Value::Null,
        problem: Some(problem),
    });

    let mut rejected = Vec::new();
    assert!(decontam::run(vec![probe], &load_corpus(), &mut rejected).is_empty());
    assert_eq!(rejected.len(), 1);
    assert_eq!(rejected[0].code, "heldout_exact_match");
}

fn load_corpus() -> decontam::HeldOut {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../evals/heldout");
    let mut loaded = decontam::load(&folder).unwrap();
    loaded
        .items
        .retain(|item| is_pilot_file(Path::new(&item.origin)));
    loaded.files.retain(|file| is_pilot_file(file));
    loaded
}

fn is_pilot_file(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name == "derivative-readiness-v1.jsonl")
}
