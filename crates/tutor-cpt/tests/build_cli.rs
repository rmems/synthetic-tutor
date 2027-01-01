//! End-to-end checks of `tutor-cpt build`: a verified-problem file in, a
//! replayable CPT release bundle out.

mod common;

use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Command, Output};

use common::{repo_heldout, unique_dir, write_problems};
use sha2::{Digest, Sha256};
use tutor_schema::{REQUIRED_DOCUMENT_CHECKS, document_json_schema};

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_tutor-cpt"))
}

fn run_build(out: &Path, problems: &Path) -> Output {
    let heldout = repo_heldout();
    bin()
        .args([
            "build",
            "--family",
            "cpt-fixture",
            "--release",
            "v1",
            "--problems",
            problems.to_str().unwrap(),
            "--heldout",
            heldout.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
            "--qa-sample-size",
            "3",
        ])
        .output()
        .expect("runs tutor-cpt")
}

fn read_jsonl(path: &Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("valid JSONL"))
        .collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let relative = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(relative, std::fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

#[test]
fn seeded_build_publishes_a_replayable_document_only_release_bundle() {
    let dir = unique_dir("cli");
    let problems_path = dir.join("problems.jsonl");
    write_problems(&problems_path, &[3, 5, 12, 14, 23]);
    let out = dir.join("out");
    let output = run_build(&out, &problems_path);
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    for file in [
        "train.jsonl",
        "validation.jsonl",
        "test.jsonl",
        "metadata.jsonl",
        "rejected/rejected.jsonl",
        "report.json",
        "qa-sample.json",
        "subject-checks.json",
        "local-manifest.json",
        "checksums.sha256",
        "schema/document.schema.json",
        "manifest.json",
        "manifest.json.sha256",
    ] {
        assert!(out.join(file).is_file(), "missing artifact {file}");
    }

    let manifest_bytes = std::fs::read(out.join("manifest.json")).unwrap();
    let manifest: serde_json::Value = serde_json::from_slice(&manifest_bytes).unwrap();
    assert_eq!(manifest["tool"]["name"], "tutor-cpt");
    assert_eq!(manifest["objective"], "cpt");
    assert_eq!(manifest["document_schema_version"], 1);
    assert_eq!(
        std::fs::read_to_string(out.join("manifest.json.sha256"))
            .unwrap()
            .trim()
            .to_owned(),
        format!("{}  manifest.json", sha256_hex(&manifest_bytes))
    );
    assert_eq!(manifest["counts"]["candidates"], 5);
    assert_eq!(manifest["counts"]["accepted"], 5);
    assert_eq!(manifest["counts"]["rejected"], 0);
    assert_eq!(manifest["counts"]["unique_documents"], 5);
    assert_eq!(manifest["counts"]["unique_lineages"], 5);
    assert_eq!(manifest["counts"]["verification_failures"], 0);
    assert_eq!(manifest["counts"]["splits"]["train"], 1);
    assert_eq!(manifest["counts"]["splits"]["validation"], 2);
    assert_eq!(manifest["counts"]["splits"]["test"], 2);
    assert_eq!(manifest["contamination"]["matches"], 0);
    assert_eq!(
        manifest["boundary_policy"]["eos_policy"],
        "consumer_appends_eos_token"
    );
    assert_eq!(manifest["boundary_policy"]["chat_template"], "none");

    // Checksums file covers every artifact except the manifest and itself.
    let checksum_lines = std::fs::read_to_string(out.join("checksums.sha256")).unwrap();
    assert!(checksum_lines.contains("train.jsonl"));
    assert!(checksum_lines.contains("local-manifest.json"));
    let mut listed = 0usize;
    for line in checksum_lines.lines() {
        let (digest, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(out.join(name)).unwrap();
        assert_eq!(digest, sha256_hex(&bytes), "checksum for {name}");
        listed += 1;
    }
    let artifacts = manifest["artifacts"].as_object().unwrap();
    assert_eq!(
        listed + 2,
        artifacts.len() + 1,
        "manifest artifacts exclude manifest itself"
    );

    // Document-only training view: no chat roles, only teaching text plus identity.
    let mut training_ids = BTreeMap::new();
    let mut all_lineages = std::collections::BTreeSet::new();
    for split in ["train", "validation", "test"] {
        for row in read_jsonl(&out.join(format!("{split}.jsonl"))) {
            let keys: Vec<_> = row.as_object().unwrap().keys().cloned().collect();
            assert_eq!(
                keys,
                vec![
                    "document_id",
                    "lineage_id",
                    "objective",
                    "split",
                    "text",
                    "topic"
                ]
            );
            assert_eq!(row["objective"], "cpt");
            assert_eq!(row["split"], split);
            assert!(row["text"].as_str().unwrap().starts_with("# "));
            assert!(
                row["text"]
                    .as_str()
                    .unwrap()
                    .contains("## Worked derivation")
            );
            assert!(!row["text"].as_str().unwrap().contains("## messages"));
            training_ids.insert(
                row["document_id"].as_str().unwrap().to_owned(),
                split.to_owned(),
            );
            all_lineages.insert(row["lineage_id"].as_str().unwrap().to_owned());
        }
    }
    assert_eq!(training_ids.len(), 5);

    // Auditable metadata sidecar maps every training document to metadata + evidence.
    let metadata = read_jsonl(&out.join("metadata.jsonl"));
    assert_eq!(metadata.len(), 5);
    for row in &metadata {
        let id = row["document_id"].as_str().unwrap();
        assert!(training_ids.contains_key(id));
        assert_eq!(row["split"], training_ids[id]);
        assert_eq!(row["objective"], "cpt");
        assert_eq!(row["rights"]["training_allowed"], true);
        assert_eq!(row["rights"]["source"], "procedural");
        let checks = row["verification"]["checks"].as_array().unwrap();
        for required in REQUIRED_DOCUMENT_CHECKS {
            assert!(
                checks
                    .iter()
                    .any(|check| { check["check"] == *required && check["result"] == "pass" }),
                "missing passing check {required}"
            );
        }
    }

    // Schema artifact matches the committed contract.
    let schema_bytes = std::fs::read(out.join("schema/document.schema.json")).unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&schema_bytes).unwrap(),
        document_json_schema()
    );

    // Report: counts, split report, contamination report, deferred token counts.
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out.join("report.json")).unwrap()).unwrap();
    assert_eq!(report["counts"]["candidates"], 5);
    assert_eq!(report["counts"]["accepted"], 5);
    assert_eq!(report["split_report"]["split_scheme"], "sha256-problem-v1");
    assert_eq!(
        report["split_report"]["problems_by_split"]
            .as_object()
            .unwrap()
            .len(),
        5
    );
    assert_eq!(report["contamination"]["matches"], 0);
    assert_eq!(
        report["contamination"]["heldout_files"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(report["token_counts"], "deferred_to_rm_2696");
    assert_eq!(
        report["boundary_policy"]["record_boundary"],
        "one_document_per_jsonl_line"
    );

    // QA sample is deterministic, cross-split and explicitly pending human review.
    let qa: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out.join("qa-sample.json")).unwrap())
            .unwrap();
    assert_eq!(qa["sample_size"], 3);
    assert_eq!(qa["human_review"], "pending_release_qa");
    let sampled = qa["documents"].as_array().unwrap();
    assert_eq!(sampled.len(), 3);
    let sampled_splits: std::collections::BTreeSet<_> = sampled
        .iter()
        .map(|doc| doc["split"].as_str().unwrap())
        .collect();
    assert!(sampled_splits.contains("train"));
    assert!(sampled_splits.contains("validation"));
    assert!(sampled_splits.contains("test"));
    for doc in sampled {
        assert_eq!(doc["qa"]["status"], "unreviewed");
        assert!(doc["text"].as_str().unwrap().contains("## Final result"));
    }

    // Separate held-out subject checks stay out of the training view.
    let subjects: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out.join("subject-checks.json")).unwrap())
            .unwrap();
    let records = subjects["files"][0]["records"].as_array().unwrap();
    assert_eq!(records.len(), 6);
    for record in records {
        let problem_id = record["record"]["problem_id"].as_str().unwrap();
        assert!(!all_lineages.contains(problem_id));
    }

    // Local manifest for downstream experiments carries digests and limits.
    let local: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out.join("local-manifest.json")).unwrap())
            .unwrap();
    assert_eq!(local["objective"], "cpt");
    assert_eq!(local["training"]["train"]["path"], "train.jsonl");
    assert_eq!(
        local["training"]["train"]["sha256"],
        sha256_hex(&std::fs::read(out.join("train.jsonl")).unwrap())
    );
    assert_eq!(local["metadata_sidecar"]["documents"], 5);
    assert_eq!(local["lineage_split_index"].as_object().unwrap().len(), 5);

    // Same inputs + same release produce byte-identical artifacts.
    let out_again = dir.join("out-again");
    let second = run_build(&out_again, &problems_path);
    assert!(
        second.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&second.stderr)
    );
    assert_eq!(snapshot(&out), snapshot(&out_again));
}
