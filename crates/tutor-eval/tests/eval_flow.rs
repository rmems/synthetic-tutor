//! Integration tests for frozen definitions, QA scope, and per-objective bundles.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use tutor_eval::bundle::{CARD_SECTIONS, build_bundle, verify_bundle};
use tutor_eval::definition::{
    Baseline, DefinitionStatus, Objective, load_definition, validate_definition,
    validate_definition_set,
};
use tutor_eval::qa::{Verdict, init_queue, record_verdict, summarize};
use tutor_eval::report::{
    EvalReport, EvalStatus, PublicationStatus, load_eval_report, publish_preflight, validate_bundle,
};
use tutor_eval::{CardMetadata, Definition, QaVerdict};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn definition(name: &str) -> Definition {
    let root = repo_root();
    load_definition(&root.join("evals/definitions").join(name)).unwrap()
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn row(id: &str) -> String {
    format!(
        r#"{{"row_id":"{id}","row_type":"correction","topic":"calculus.derivatives.power_rule","messages":[{{"role":"system","content":"s"}}],"provenance":{{"taxonomy_id":"derivatives.power_rule_overgeneralised"}}}}"#
    )
}

fn write_source(root: &Path, family: &str, release: &str, rows: &[String]) -> PathBuf {
    std::fs::create_dir_all(root).unwrap();
    let split_rows = BTreeMap::from([
        ("train", rows.to_vec()),
        ("validation", vec![]),
        ("test", vec![]),
    ]);
    let mut artifacts = serde_json::Map::new();
    for (split, items) in &split_rows {
        let mut content = items.join("\n");
        if !items.is_empty() {
            content.push('\n');
        }
        let bytes = content.as_bytes();
        std::fs::write(root.join(format!("{split}.jsonl")), bytes).unwrap();
        artifacts.insert(
            format!("{split}.jsonl"),
            serde_json::json!({"sha256": sha256(bytes), "bytes": bytes.len()}),
        );
    }
    let manifest = serde_json::json!({
        "tool": {"name": "tutor-build", "version": "0.1.0"},
        "family": family,
        "release": release,
        "split_scheme": "sha256",
        "split_ratios": {"train": 90.0, "validation": 5.0, "test": 5.0},
        "near_duplicate_threshold": 0.9,
        "counts": {
            "accepted": rows.len(),
            "rejected": 0,
            "splits": {"train": rows.len(), "validation": 0, "test": 0},
            "topics": {},
            "taxonomy_ids": {},
            "rejected_by_reason": {}
        },
        "inputs": {"rows": [], "problems": [], "heldout": [], "previous_manifest": []},
        "artifacts": artifacts,
        "assignments": {"rows": {}, "problems": {}}
    });
    let bytes = serde_json::to_vec_pretty(&manifest).unwrap();
    std::fs::write(root.join("manifest.json"), &bytes).unwrap();
    std::fs::write(root.join("manifest.json.sha256"), sha256(&bytes)).unwrap();
    root.to_owned()
}

fn card() -> CardMetadata {
    CardMetadata {
        coverage: vec!["calculus.derivatives.power_rule".to_owned()],
        provenance: "Procedural generators; see run manifest.".to_owned(),
        permitted_uses: "Research and tutoring model post-training.".to_owned(),
        verification: "Independent recompute per row.".to_owned(),
        limits: vec!["Smoke fixture only.".to_owned()],
    }
}

fn pass_queue(
    def: &Definition,
    family: &str,
    rows: &[PathBuf],
    sample: usize,
) -> tutor_eval::QaQueue {
    let mut queue = init_queue(def, family, rows, sample, 0).unwrap();
    let item_ids: Vec<String> = queue
        .items
        .iter()
        .map(|item| item.item_id.clone())
        .collect();
    for item_id in item_ids {
        let checks = tutor_eval::qa::criteria_for(queue.objective)
            .iter()
            .map(|criterion| ((*criterion).to_owned(), true))
            .collect();
        record_verdict(
            &mut queue,
            &item_id,
            QaVerdict {
                reviewer: "independent-review-1".to_owned(),
                result: Verdict::Pass,
                checks,
                defects: vec![],
                notes: String::new(),
            },
        )
        .unwrap();
    }
    queue
}

fn measured_eval(def: &Definition, family: &str) -> EvalReport {
    EvalReport {
        schema_version: 1,
        objective: def.objective,
        family: family.to_owned(),
        definition_version: def.version.clone(),
        scorer_version: def.scorer_version.clone(),
        baseline: Baseline {
            model: def.baseline.model.clone(),
            revision: Some("named-checkpoint-revision".to_owned()),
        },
        status: EvalStatus::Measured,
        metrics: BTreeMap::from([("diagnosis_accuracy".to_owned(), 0.8)]),
        evidence: vec!["local-smoke-report.json".to_owned()],
        note: String::new(),
    }
}

#[test]
fn shipped_definitions_are_frozen_and_cross_objective_clean() {
    let root = repo_root();
    let sft = definition("sft-v1.json");
    let cpt = definition("cpt-v1.json");
    assert_eq!(sft.objective, Objective::Sft);
    assert_eq!(sft.status, DefinitionStatus::Ready);
    assert_eq!(sft.scorer_version, "tutoring-rubric-v1");
    assert_eq!(sft.baseline.model, "google/gemma-4-E2B");
    validate_definition(&sft, &root).unwrap();
    assert_eq!(cpt.objective, Objective::Cpt);
    assert_eq!(cpt.status, DefinitionStatus::PendingInputs);
    validate_definition(&cpt, &root).unwrap();
    validate_definition_set(&[sft, cpt]).unwrap();
}

#[test]
fn cross_objective_leakage_is_rejected() {
    let sft = definition("sft-v1.json");
    let mut leaked = sft.clone();
    leaked.objective = Objective::Cpt;
    leaked.version = "cpt-leaked".to_owned();
    let error = validate_definition_set(&[sft.clone(), leaked])
        .unwrap_err()
        .to_string();
    assert!(error.contains("cross_objective_leakage"), "{error}");

    let mut duplicated = sft.clone();
    duplicated.objective = Objective::Cpt;
    duplicated.version = "cpt-duplicate".to_owned();
    duplicated.sources = vec![tutor_eval::Source {
        path: "evals/heldout/other.jsonl".to_owned(),
        sha256: "a".repeat(64),
        split: "test".to_owned(),
        tasks: vec![tutor_eval::Task {
            task_id: sft.sources[0].tasks[0].task_id.clone(),
            topic: sft.sources[0].tasks[0].topic.clone(),
        }],
    }];
    let error = validate_definition_set(&[sft, duplicated])
        .unwrap_err()
        .to_string();
    assert!(error.contains("cross_objective_leakage"), "{error}");
}

#[test]
fn qa_queue_is_deterministic_and_records_rates() {
    let def = definition("sft-v1.json");
    let dir = tempfile::tempdir().unwrap();
    let rows_path = dir.path().join("rows.jsonl");
    let rows: Vec<String> = (0..5).map(|i| row(&format!("row-{i}"))).collect();
    std::fs::write(&rows_path, rows.join("\n")).unwrap();

    let first = init_queue(&def, "fx", std::slice::from_ref(&rows_path), 3, 7).unwrap();
    let second = init_queue(&def, "fx", std::slice::from_ref(&rows_path), 3, 7).unwrap();
    assert_eq!(
        first.items.iter().map(|i| &i.item_id).collect::<Vec<_>>(),
        second.items.iter().map(|i| &i.item_id).collect::<Vec<_>>()
    );
    assert_eq!(first.items.len(), 3);

    let mut queue = first;
    let item = queue.items[0].item_id.clone();
    let mut checks = BTreeMap::new();
    for criterion in tutor_eval::qa::criteria_for(queue.objective) {
        checks.insert((*criterion).to_owned(), true);
    }
    let summary = summarize(&queue).unwrap();
    assert_eq!(summary.status, tutor_eval::QaStatus::Pending);

    record_verdict(
        &mut queue,
        &item,
        QaVerdict {
            reviewer: "r1".to_owned(),
            result: Verdict::Pass,
            checks: checks.clone(),
            defects: vec![],
            notes: String::new(),
        },
    )
    .unwrap();
    // Duplicate verdict is rejected: defects feed a new version, not overwrite this item.
    assert!(
        record_verdict(
            &mut queue,
            &item,
            QaVerdict {
                reviewer: "r1".to_owned(),
                result: Verdict::Pass,
                checks,
                defects: vec![],
                notes: String::new(),
            },
        )
        .is_err()
    );

    let second_item = queue.items[1].item_id.clone();
    let mut bad_checks = BTreeMap::new();
    for criterion in tutor_eval::qa::criteria_for(queue.objective) {
        bad_checks.insert((*criterion).to_owned(), true);
    }
    bad_checks.insert("no_answer_dumping".to_owned(), false);
    record_verdict(
        &mut queue,
        &second_item,
        QaVerdict {
            reviewer: "r2".to_owned(),
            result: Verdict::Fail,
            checks: bad_checks,
            defects: vec!["answer_dumped".to_owned()],
            notes: String::new(),
        },
    )
    .unwrap();
    let summary = summarize(&queue).unwrap();
    assert_eq!(summary.reviewed, 2);
    assert_eq!(summary.failed, 1);
    assert_eq!(summary.defects_by_reason["answer_dumped"], 1);
    assert_eq!(summary.check_failure_rates["no_answer_dumping"], 0.5);
    assert_eq!(summary.status, tutor_eval::QaStatus::Pending);
}

#[test]
fn sft_bundle_validates_with_its_own_qa_and_eval() {
    let dir = tempfile::tempdir().unwrap();
    let def = definition("sft-v1.json");
    let rows: Vec<String> = (0..3).map(|i| row(&format!("row-{i}"))).collect();
    let source = write_source(&dir.path().join("source"), "fx", "v1", &rows);
    let bundle = dir.path().join("bundle-sft");
    let release = build_bundle(&source, "fx", Objective::Sft, "v1", &card(), &bundle).unwrap();
    assert_eq!(release.objective, Objective::Sft);
    assert!(bundle.join("CARD.md").exists());
    let card_text = std::fs::read_to_string(bundle.join("CARD.md")).unwrap();
    for section in CARD_SECTIONS {
        assert!(card_text.contains(section), "missing {section}");
    }
    // Rebuilding into an existing bundle is refused: releases are immutable.
    assert!(build_bundle(&source, "fx", Objective::Sft, "v1", &card(), &bundle).is_err());

    let rows: Vec<PathBuf> = ["train.jsonl", "validation.jsonl", "test.jsonl"]
        .iter()
        .map(|name| bundle.join(name))
        .collect();
    let queue = pass_queue(&def, "fx", &rows, 3);
    assert_eq!(
        summarize(&queue).unwrap().status,
        tutor_eval::QaStatus::Passed
    );
    let eval = measured_eval(&def, "fx");
    let report = validate_bundle(&bundle, Some(&queue), Some(&eval), Some(&def), 3).unwrap();
    assert!(report.ready, "outstanding: {:?}", report.outstanding);
    assert_eq!(report.objective, Objective::Sft);
    assert_eq!(report.qa.as_ref().unwrap().family, "fx");
    assert_eq!(report.eval.as_ref().unwrap().status, EvalStatus::Measured);

    // Tampering with an exported file invalidates the bundle digest.
    let mut bytes = std::fs::read(bundle.join("train.jsonl")).unwrap();
    bytes.push(b'\n');
    std::fs::write(bundle.join("train.jsonl"), bytes).unwrap();
    let error = verify_bundle(&bundle).unwrap_err().to_string();
    assert!(error.contains("bundle_digest_mismatch"), "{error}");
}

#[test]
fn other_objective_qa_or_eval_cannot_be_inherited() {
    let dir = tempfile::tempdir().unwrap();
    let sft = definition("sft-v1.json");
    let cpt = definition("cpt-v1.json");
    let rows: Vec<String> = (0..3).map(|i| row(&format!("row-{i}"))).collect();
    let source = write_source(&dir.path().join("source"), "fx", "v1", &rows);
    let bundle = dir.path().join("bundle-sft");
    build_bundle(&source, "fx", Objective::Sft, "v1", &card(), &bundle).unwrap();

    // A QA queue created for CPT cannot approve the SFT bundle.
    let rows_path = vec![bundle.join("train.jsonl")];
    let mut cpt_queue = init_queue(&cpt, "fx", &rows_path, 3, 0).unwrap();
    let item_ids: Vec<String> = cpt_queue
        .items
        .iter()
        .map(|item| item.item_id.clone())
        .collect();
    for item_id in item_ids {
        let checks = tutor_eval::qa::criteria_for(Objective::Cpt)
            .iter()
            .map(|criterion| ((*criterion).to_owned(), true))
            .collect();
        record_verdict(
            &mut cpt_queue,
            &item_id,
            QaVerdict {
                reviewer: "r".to_owned(),
                result: Verdict::Pass,
                checks,
                defects: vec![],
                notes: String::new(),
            },
        )
        .unwrap();
    }
    let sft_eval = measured_eval(&sft, "fx");
    let error = validate_bundle(&bundle, Some(&cpt_queue), Some(&sft_eval), Some(&sft), 3)
        .unwrap_err()
        .to_string();
    assert!(error.contains("qa_scope_mismatch"), "{error}");

    // A measured CPT report cannot stand in for the SFT result either.
    let sft_queue = pass_queue(&sft, "fx", &rows_path, 3);
    let cpt_eval = EvalReport {
        schema_version: 1,
        objective: Objective::Cpt,
        family: "fx".to_owned(),
        definition_version: cpt.version.clone(),
        scorer_version: cpt.scorer_version.clone(),
        baseline: cpt.baseline.clone(),
        status: EvalStatus::Measured,
        metrics: BTreeMap::from([("task_accuracy".to_owned(), 0.9)]),
        evidence: vec!["cpt-smoke.json".to_owned()],
        note: String::new(),
    };
    let error = validate_bundle(&bundle, Some(&sft_queue), Some(&cpt_eval), Some(&sft), 3)
        .unwrap_err()
        .to_string();
    assert!(error.contains("eval_scope_mismatch"), "{error}");
}

#[test]
fn cpt_bundle_reports_pending_without_invalidating_sft() {
    let dir = tempfile::tempdir().unwrap();
    let cpt = definition("cpt-v1.json");
    let rows: Vec<String> = (0..3).map(|i| row(&format!("row-{i}"))).collect();
    let source = write_source(&dir.path().join("source"), "fx", "v1", &rows);
    let bundle = dir.path().join("bundle-cpt");
    build_bundle(&source, "fx", Objective::Cpt, "v1", &card(), &bundle).unwrap();
    let rows_path = vec![bundle.join("train.jsonl")];
    let queue = pass_queue(&cpt, "fx", &rows_path, 3);
    let pending = EvalReport {
        schema_version: 1,
        objective: Objective::Cpt,
        family: "fx".to_owned(),
        definition_version: cpt.version.clone(),
        scorer_version: cpt.scorer_version.clone(),
        baseline: cpt.baseline.clone(),
        status: EvalStatus::Pending,
        metrics: BTreeMap::new(),
        evidence: vec![],
        note: "verified CPT documents pending".to_owned(),
    };
    let report = validate_bundle(&bundle, Some(&queue), Some(&pending), Some(&cpt), 3).unwrap();
    assert_eq!(report.objective, Objective::Cpt);
    assert!(!report.ready);
    assert!(
        report
            .outstanding
            .iter()
            .any(|m| m.contains("eval_measurement: pending"))
    );

    // Measured eval claims are impossible while the CPT definition has pending inputs.
    let measured = measured_eval(&cpt, "fx");
    let error = validate_bundle(&bundle, Some(&queue), Some(&measured), Some(&cpt), 3)
        .unwrap_err()
        .to_string();
    assert!(error.contains("eval_inputs_pending"), "{error}");
}

#[test]
fn publish_preflight_records_blockers_and_never_uploads() {
    let dir = tempfile::tempdir().unwrap();
    let sft = definition("sft-v1.json");
    let rows: Vec<String> = (0..3).map(|i| row(&format!("row-{i}"))).collect();
    let source = write_source(&dir.path().join("source"), "fx", "v1", &rows);
    let bundle = dir.path().join("bundle-sft");
    build_bundle(&source, "fx", Objective::Sft, "v1", &card(), &bundle).unwrap();
    let rows_path = vec![bundle.join("train.jsonl")];
    let queue = pass_queue(&sft, "fx", &rows_path, 3);
    let pending = EvalReport {
        schema_version: 1,
        objective: Objective::Sft,
        family: "fx".to_owned(),
        definition_version: sft.version.clone(),
        scorer_version: sft.scorer_version.clone(),
        baseline: sft.baseline.clone(),
        status: EvalStatus::Pending,
        metrics: BTreeMap::new(),
        evidence: vec![],
        note: String::new(),
    };
    let out = dir.path().join("publication.json");
    let report = publish_preflight(
        &bundle,
        Some(&queue),
        Some(&pending),
        Some(&sft),
        3,
        "rmems/synthetic-tutor-derivatives",
        &out,
    )
    .unwrap();
    assert_eq!(report.status, PublicationStatus::Blocked);
    assert!(
        report
            .blockers
            .iter()
            .any(|b| b.contains("eval_measurement"))
    );
    assert!(
        !report.blockers.iter().any(|b| b.contains("not checked")),
        "unchecked account must not add a sentinel blocker: {:?}",
        report.blockers
    );
    assert!(report.account.failure.is_none());
    let written: serde_json::Value = serde_json::from_slice(&std::fs::read(&out).unwrap()).unwrap();
    assert_eq!(written["status"], "blocked");
    assert_eq!(written["objective"], "sft");
}

#[test]
fn cli_freeze_check_passes_on_shipped_definitions() {
    let root = repo_root();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_tutor-eval"))
        .args([
            "freeze-check",
            "--definitions",
            "evals/definitions",
            "--root",
            ".",
        ])
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["valid"], true);
    assert_eq!(value["definitions"].as_array().unwrap().len(), 2);
}

#[test]
fn eval_report_loader_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("eval.json");
    let report = EvalReport {
        schema_version: 1,
        objective: Objective::Sft,
        family: "fx".to_owned(),
        definition_version: "sft-v1".to_owned(),
        scorer_version: "tutoring-rubric-v1".to_owned(),
        baseline: Baseline {
            model: "google/gemma-4-E2B".to_owned(),
            revision: Some("rev".to_owned()),
        },
        status: EvalStatus::Measured,
        metrics: BTreeMap::from([("final_correctness".to_owned(), 0.9)]),
        evidence: vec!["run.json".to_owned()],
        note: String::new(),
    };
    tutor_eval::write_json(&path, &report).unwrap();
    let loaded = load_eval_report(&path).unwrap();
    assert_eq!(loaded.objective, Objective::Sft);
    assert_eq!(loaded.metrics["final_correctness"], 0.9);
}
