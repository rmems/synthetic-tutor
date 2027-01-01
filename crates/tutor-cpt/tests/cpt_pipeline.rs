//! Library-level checks for document verification, candidate rejection and
//! CPT/SFT split alignment.

mod common;

use std::collections::BTreeMap;

use common::{
    repo_heldout, unique_dir, verified_binomial, verified_document, write_documents, write_problems,
};
use tutor_cpt::{BuildConfig, BuildError, build, verify_document};
use tutor_schema::{CheckResult, DocumentObjective, QaStatus};

fn config(out: &std::path::Path, problems: &std::path::Path) -> BuildConfig {
    BuildConfig {
        family: "cpt-fixture".to_owned(),
        release: "v1".to_owned(),
        problems: problems.to_owned(),
        documents: Vec::new(),
        heldout_dir: repo_heldout(),
        out_dir: out.to_owned(),
        previous_manifest: None,
        sft_manifest: None,
        qa_sample_size: 2,
    }
}

fn read_jsonl(path: &std::path::Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("valid JSONL"))
        .collect()
}

#[test]
fn procedural_document_verifies_and_passes_release_validation() {
    let problem = verified_binomial(3);
    let candidate = tutor_cpt::template::generate_candidate(&problem).expect("candidate");
    assert!(
        candidate.verification.is_none(),
        "candidate has no evidence yet"
    );
    candidate.validate().expect("candidate schema-valid");
    let verified = verify_document(&candidate, &problem).expect("verifies");
    verified.validate_for_release().expect("release-valid");
    let evidence = verified.verification.as_ref().expect("evidence attached");
    assert_eq!(evidence.recomputed_answer, problem.answer);
    assert_eq!(
        evidence.checks.len(),
        tutor_schema::REQUIRED_DOCUMENT_CHECKS.len()
    );
    assert!(
        evidence
            .checks
            .iter()
            .all(|check| check.result == CheckResult::Pass)
    );
    assert!(verified.render().contains("## Independent check"));
    assert_eq!(verified.objective, DocumentObjective::Cpt);
    assert_eq!(verified.metadata.qa.status, QaStatus::Unreviewed);
}

#[test]
fn faulty_intermediate_step_with_correct_final_value_is_rejected() {
    let problem = verified_binomial(3);
    let mut document = verified_document(&problem);
    let answer = match problem.answer {
        tutor_schema::Answer::Integer { value } => value,
    };
    // Replace the derivative claim with a wrong polynomial that still evaluates
    // to the correct final value at the evaluation point, and keep the original
    // (passing) evidence attached: the deep replay must still reject it.
    let point = *problem.parameters.point();
    let verified = &document.verification;
    assert!(verified.is_some());
    document.worked_steps[0].claim = tutor_schema::Step::DifferentiatePolynomial {
        input: vec![0, 1, 0, 2],
        output: vec![0, 0, answer],
    };
    document.worked_steps[1].claim = tutor_schema::Step::EvaluatePolynomial {
        coefficients: vec![0, 0, answer],
        point,
        value: answer,
    };
    let failure = verify_document(&document, &problem).expect_err("invalid step must fail");
    assert_eq!(failure.code, "faulty_intermediate_step");
}

#[test]
fn binding_rights_and_evidence_tampering_are_rejected() {
    let problem = verified_binomial(5);
    let base = verified_document(&problem);

    let mut wrong_answer = base.clone();
    wrong_answer.final_result.answer = tutor_schema::Answer::Integer { value: 999_999 };
    assert_eq!(
        verify_document(&wrong_answer, &problem).unwrap_err().code,
        "answer_mismatch"
    );

    let mut wrong_lineage = base.clone();
    wrong_lineage.metadata.lineage.problem_id = "other/v1/seed-0".to_owned();
    assert_eq!(
        verify_document(&wrong_lineage, &problem).unwrap_err().code,
        "source_problem_mismatch"
    );

    let mut wrong_sha = base.clone();
    wrong_sha.metadata.lineage.source_problem_sha256 = "0".repeat(64);
    assert_eq!(
        verify_document(&wrong_sha, &problem).unwrap_err().code,
        "source_problem_mismatch"
    );

    let mut forbidden_rights = base.clone();
    forbidden_rights.metadata.rights.training_allowed = false;
    assert_eq!(
        verify_document(&forbidden_rights, &problem)
            .unwrap_err()
            .code,
        "rights_not_allowed"
    );

    let mut bad_evidence = base.clone();
    bad_evidence.verification.as_mut().unwrap().checks[0].result = CheckResult::Fail;
    assert_eq!(
        verify_document(&bad_evidence, &problem).unwrap_err().code,
        "invalid_verification_evidence"
    );

    let mut missing_evidence = base.clone();
    missing_evidence.verification = None;
    missing_evidence.independent_check.method = "other".to_owned();
    assert_eq!(
        verify_document(&missing_evidence, &problem)
            .unwrap_err()
            .code,
        "invalid_independent_check"
    );
}

#[test]
fn supplied_faulty_missing_evidence_and_dialogue_inputs_are_rejected() {
    let dir = unique_dir("negative-inputs");
    let problems_path = dir.join("problems.jsonl");
    let problems = write_problems(&problems_path, &[3, 5, 12]);
    let by_seed = |seed: u64| {
        problems
            .iter()
            .find(|problem| problem.generator.seed == seed)
            .unwrap()
    };

    // 1. Faulty intermediate step, correct final value.
    let mut faulty = verified_document(by_seed(3));
    let answer = match by_seed(3).answer {
        tutor_schema::Answer::Integer { value } => value,
    };
    let point = *by_seed(3).parameters.point();
    faulty.worked_steps[0].claim = tutor_schema::Step::DifferentiatePolynomial {
        input: vec![0, 1, 0, 2],
        output: vec![0, 0, answer],
    };
    faulty.worked_steps[1].claim = tutor_schema::Step::EvaluatePolynomial {
        coefficients: vec![0, 0, answer],
        point,
        value: answer,
    };
    let faulty_path = dir.join("faulty.jsonl");
    write_documents(&faulty_path, &[faulty]);
    let mut cfg = config(&dir.join("out-faulty"), &problems_path);
    cfg.documents = vec![faulty_path];
    let report = build(&cfg).unwrap();
    assert_eq!(report.accepted, 0);
    assert_eq!(report.rejected, 1);
    assert_eq!(
        report.rejected_by_reason.get("faulty_intermediate_step"),
        Some(&1)
    );

    // 2. Missing verification evidence on a supplied document.
    let mut missing = verified_document(by_seed(5));
    missing.verification = None;
    let missing_path = dir.join("missing.jsonl");
    write_documents(&missing_path, &[missing]);
    let mut cfg = config(&dir.join("out-missing"), &problems_path);
    cfg.documents = vec![missing_path];
    let report = build(&cfg).unwrap();
    assert_eq!(report.accepted, 0);
    assert_eq!(
        report
            .rejected_by_reason
            .get("missing_verification_evidence"),
        Some(&1)
    );

    // 3. Dialogue-shaped input (the committed gold SFT row).
    let gold = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../datasets/gold/gold-derivatives-chain-rule.json");
    let mut cfg = config(&dir.join("out-dialogue"), &problems_path);
    cfg.documents = vec![gold];
    let report = build(&cfg).unwrap();
    assert_eq!(report.accepted, 0);
    assert_eq!(
        report.rejected_by_reason.get("dialogue_shaped_input"),
        Some(&1)
    );
}

#[test]
fn decontamination_blocks_heldout_statement_and_dedup_removes_duplicates() {
    let dir = unique_dir("contam");
    let problems_path = dir.join("problems.jsonl");
    let problems = write_problems(&problems_path, &[3, 5]);
    let seed3 = problems
        .iter()
        .find(|problem| problem.generator.seed == 3)
        .unwrap();

    // Held-out record with an identical statement under another ID.
    let heldout_dir = dir.join("heldout");
    std::fs::create_dir_all(&heldout_dir).unwrap();
    let record = serde_json::json!({
        "problem_id": "heldout/renamed",
        "topic": seed3.topic,
        "statement": seed3.statement,
        "reference": "held-out reference"
    });
    std::fs::write(heldout_dir.join("held.jsonl"), format!("{record}\n")).unwrap();

    let mut cfg = config(&dir.join("out-held"), &problems_path);
    cfg.heldout_dir = heldout_dir.clone();
    let report = build(&cfg).unwrap();
    assert_eq!(report.accepted, 1, "only seed 5 survives");
    assert_eq!(
        report.rejected_by_reason.get("heldout_exact_match"),
        Some(&1)
    );

    // Duplicate supplied documents (same lineage/text, different doc ID).
    let mut first = verified_document(seed3);
    first.document_id = "cpt:duplicate-a".to_owned();
    let mut second = verified_document(seed3);
    second.document_id = "cpt:duplicate-b".to_owned();
    let docs_path = dir.join("dupes.jsonl");
    write_documents(&docs_path, &[first, second]);
    let mut cfg = config(&dir.join("out-dedup"), &problems_path);
    cfg.documents = vec![docs_path];
    // Use a held-out dir with an unrelated record so the duplicate reaches dedup.
    let unrelated = dir.join("heldout-unrelated");
    std::fs::create_dir_all(&unrelated).unwrap();
    std::fs::write(
        unrelated.join("other.jsonl"),
        format!(
            "{}\n",
            serde_json::json!({
                "problem_id": "heldout/other",
                "topic": "calculus.derivatives.power_rule",
                "statement": "A completely different held-out statement about limits.",
                "reference": "unrelated"
            })
        ),
    )
    .unwrap();
    cfg.heldout_dir = unrelated;
    let report = build(&cfg).unwrap();
    assert_eq!(report.accepted, 1);
    assert_eq!(report.rejected_by_reason.get("exact_duplicate"), Some(&1));
}

#[test]
fn sft_manifest_is_read_only_and_train_only_overlap_is_recorded() {
    let dir = unique_dir("sft");
    let problems_path = dir.join("problems.jsonl");
    let problems = write_problems(&problems_path, &[3, 5, 12]);
    let seed3 = &problems
        .iter()
        .find(|p| p.generator.seed == 3)
        .unwrap()
        .problem_id;

    let sft_dir = dir.join("sft-release");
    std::fs::create_dir_all(&sft_dir).unwrap();
    let sft_manifest = sft_dir.join("manifest.json");
    let sft_train = sft_dir.join("train.jsonl");
    std::fs::write(&sft_train, "{\"row_id\":\"sft-row\"}\n").unwrap();
    let manifest = serde_json::json!({
        "tool": {"name": "tutor-build", "version": "0.1.0"},
        "family": "derivatives-pilot",
        "release": "v1",
        "assignments": {
            "rows": {"sft-row": "train"},
            "problems": { seed3: "train" }
        }
    });
    std::fs::write(
        &sft_manifest,
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();
    let before = (
        std::fs::read(&sft_manifest).unwrap(),
        std::fs::read(&sft_train).unwrap(),
    );

    let mut cfg = config(&dir.join("out"), &problems_path);
    cfg.sft_manifest = Some(sft_manifest.clone());
    let report = build(&cfg).unwrap();
    assert_eq!(report.accepted, 3);
    let after = (
        std::fs::read(&sft_manifest).unwrap(),
        std::fs::read(&sft_train).unwrap(),
    );
    assert_eq!(before, after, "CPT build must not change the SFT release");

    let report_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(cfg.out_dir.join("report.json")).unwrap())
            .unwrap();
    assert_eq!(report_json["cross_objective"]["train_only_reuse"], 1);
    assert_eq!(
        report_json["cross_objective"]["shared_lineages"][0]["problem_id"],
        *seed3
    );
    assert_eq!(
        report_json["cross_objective"]["shared_lineages"][0]["train_only"],
        true
    );

    // A previous CPT manifest that conflicts with the SFT manifest fails closed.
    let previous = dir.join("previous-manifest.json");
    let cpt_manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(cfg.out_dir.join("manifest.json")).unwrap())
            .unwrap();
    std::fs::write(
        &previous,
        serde_json::to_string_pretty(&cpt_manifest).unwrap(),
    )
    .unwrap();
    let conflicting_sft = dir.join("sft-conflict.json");
    let mut conflict = manifest.clone();
    conflict["assignments"]["problems"] = serde_json::json!({ seed3: "validation" });
    std::fs::write(
        &conflicting_sft,
        serde_json::to_string_pretty(&conflict).unwrap(),
    )
    .unwrap();
    let mut cfg2 = config(&dir.join("out-conflict"), &problems_path);
    cfg2.previous_manifest = Some(previous);
    cfg2.sft_manifest = Some(conflicting_sft);
    let error = build(&cfg2).expect_err("conflicting frozen splits must fail");
    assert!(matches!(error, BuildError::FrozenConflict(_)), "{error}");
}

#[test]
fn manifest_assignments_are_json_objects_keyed_by_document_and_problem() {
    let dir = unique_dir("assignments");
    let problems_path = dir.join("problems.jsonl");
    write_problems(&problems_path, &[3, 5]);
    let cfg = config(&dir.join("out"), &problems_path);
    build(&cfg).unwrap();
    let manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(cfg.out_dir.join("manifest.json")).unwrap())
            .unwrap();
    let documents = manifest["assignments"]["documents"].as_object().unwrap();
    let problems = manifest["assignments"]["problems"].as_object().unwrap();
    assert_eq!(documents.len(), 2);
    assert_eq!(problems.len(), 2);
    for (document_id, split) in documents {
        assert!(document_id.starts_with("cpt:"));
        assert!(matches!(
            split.as_str().unwrap(),
            "train" | "validation" | "test"
        ));
    }
    let metadata = read_jsonl(&cfg.out_dir.join("metadata.jsonl"));
    assert_eq!(metadata.len(), 2);
    for row in metadata {
        assert_eq!(row["objective"], "cpt");
        assert!(row["verification"]["checks"].is_array());
        assert!(row["text_sha256"].as_str().unwrap().len() == 64);
    }
    let _map: BTreeMap<String, String> = documents
        .iter()
        .map(|(key, value)| (key.clone(), value.as_str().unwrap().to_owned()))
        .collect();
}
