#![allow(dead_code)]
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use tutor_schema::{InstructionalDocument, Problem};

pub fn unique_dir(name: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("tutor-cpt-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

pub fn verified_binomial(seed: u64) -> Problem {
    let problem = tutor_generate::binomial_derivative_at_point(seed).expect("seed is valid");
    tutor_verify::verify(&problem).expect("test fixture problem verifies")
}

pub fn write_problems(path: &Path, seeds: &[u64]) -> Vec<Problem> {
    let mut problems: Vec<Problem> = seeds.iter().map(|&seed| verified_binomial(seed)).collect();
    problems.sort_by(|a, b| a.problem_id.cmp(&b.problem_id));
    let mut text = String::new();
    for problem in &problems {
        text.push_str(&serde_json::to_string(problem).unwrap());
        text.push('\n');
    }
    std::fs::write(path, text).unwrap();
    problems
}

pub fn write_documents(path: &Path, documents: &[InstructionalDocument]) {
    let mut text = String::new();
    for document in documents {
        text.push_str(&serde_json::to_string(document).unwrap());
        text.push('\n');
    }
    std::fs::write(path, text).unwrap();
}

pub fn verified_document(problem: &Problem) -> InstructionalDocument {
    let candidate = tutor_cpt::template::generate_candidate(problem).expect("candidate");
    tutor_cpt::verify_document(&candidate, problem).expect("candidate verifies")
}

pub fn repo_heldout() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../evals/heldout")
}
