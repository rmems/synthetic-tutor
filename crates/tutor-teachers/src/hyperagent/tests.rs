use super::pack::validate_baseline;
use super::*;
use tutor_generate::student::{AttemptSpec, simulate};
use tutor_schema::{DialogueRow, Problem};
use tutor_schema::{MisconceptionId, Persistence};

fn chain_problem(seed: u64, point: i64) -> Problem {
    let inner = 1 + 2 * point;
    let outer_slope = 2 * inner;
    let answer = outer_slope * 2;
    let raw = json!({
        "schema_version": 1,
        "problem_id": format!("chain_rule_at_point/v1/seed-{seed}"),
        "topic": "calculus.derivatives.chain_rule",
        "generator": {"name": "chain_rule_at_point", "version": 1, "language": "julia",
                      "runtime_version": "fixture", "seed": seed},
        "statement": format!("Let p(x) = x^2 and q(x) = 2x + 1. If h(x) = p(q(x)), compute h'({point})."),
        "parameters": {"kind": "chain_rule_at_point", "outer": [0,0,1], "inner": [1,2], "point": point},
        "difficulty": {"max_degree": 2, "coefficient_bound": 9, "point_bound": 5},
        "answer": {"kind": "integer", "value": answer},
        "steps": [
            {"kind": "evaluate_polynomial", "coefficients": [1,2], "point": point, "value": inner},
            {"kind": "differentiate_polynomial", "input": [0,0,1], "output": [0,2]},
            {"kind": "differentiate_polynomial", "input": [1,2], "output": [2]},
            {"kind": "evaluate_polynomial", "coefficients": [0,2], "point": inner, "value": outer_slope},
            {"kind": "evaluate_polynomial", "coefficients": [2], "point": point, "value": 2},
            {"kind": "multiply", "factors": [outer_slope,2], "value": answer}
        ],
        "misconception_ids": ["derivatives.chain_rule"]
    });
    tutor_verify::verify(&Problem::from_value(raw).unwrap()).unwrap()
}

fn baseline() -> (Problem, AttemptSpec, DialogueRow) {
    let problem = chain_problem(7, 1);

    let spec = AttemptSpec {
        correct: Some(false),
        misconception: Some(MisconceptionId::DerivativesChainRule),
        persistence: Some(Persistence::CorrectsAfterL1),
        ..AttemptSpec::seeded(7)
    };
    let attempt = simulate(&problem, &spec).unwrap();
    let row = DialogueRow::from_value(json!({
        "schema_version": 1, "row_id": "chain-rule-fixture",
        "row_type": "correction", "problem_id": problem.problem_id, "topic": problem.topic,
        "system_prompt_version": 1, "misconceptions": [attempt.misconception.unwrap()],
        "hint_levels_reached": [1], "gold": false,
        "turns": [
            {"role": "system", "content": "Guide the student."},
            attempt.student_turns[0],
            {"role": "tutor", "kind": "diagnosis", "content": "Which derivative factor is missing?"},
            attempt.student_turns[1],
            {"role": "tutor", "kind": "hint", "hint_level": 1, "content": "Look at the inner function."},
            attempt.student_turns[2],
            {"role": "tutor", "kind": "closing", "reveals_final_answer": true,
             "content": "Confirmed: h'(1) = 12. Multiply by the inner derivative. Try (1 + 3x)^2."}
        ],
        "provenance": {"source": "generated", "generator": {"name": "fixture", "version": 1},
                       "taxonomy_version": attempt.provenance.taxonomy_version}
    })).unwrap();
    (problem, spec, row)
}

struct ImportFixture {
    root: tempfile::TempDir,
    problem: Problem,
    row: DialogueRow,
    artifact: Value,
    manifest: Value,
}

impl ImportFixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let (problem, spec, row) = baseline();
        let problem_path = root.path().join("problem.json");
        let spec_path = root.path().join("spec.json");
        let row_path = root.path().join("row.json");
        let pack_path = root.path().join("pack.json");
        write_new(&problem_path, &problem).unwrap();
        write_new(&spec_path, &spec).unwrap();
        write_new(&row_path, &row).unwrap();
        export_task_pack(
            HyperagentModel::KimiK3,
            BaselinePaths {
                problem: &problem_path,
                attempt_spec: &spec_path,
                dialogue: &row_path,
            },
            &pack_path,
        )
        .unwrap();
        let pack_sha = sha256(&std::fs::read(&pack_path).unwrap());
        let artifact = json!({
            "version": 1, "channel": "hyperagent", "model": "Kimi K3",
            "task_pack_sha256": pack_sha,
            "replacements": [
                {"turn_index": 2, "content": "What factor should follow the outer derivative?"},
                {"turn_index": 4, "content": "Check the derivative of the inner function."}
            ]
        });
        let manifest = json!({
            "version": 1, "channel": "hyperagent", "model": "Kimi K3",
            "task_pack_sha256": pack_sha, "recorded_at": "2026-12-17T00:00:00Z",
            "thread_id": "fixture-thread", "run_id": "fixture-run",
            "serving_provider": "fixture-provider", "served_revision": "fixture-revision",
            "artifact_sha256": sha256(artifact.to_string().as_bytes()),
        });
        Self {
            root,
            problem,
            row,
            artifact,
            manifest,
        }
    }

    fn check_pilot(&self, heldout: &[Problem]) -> PilotAdmission {
        let root = self.root.path();
        let path = root.join("typed-heldout.json");
        std::fs::write(&path, serde_json::to_vec(heldout).unwrap()).unwrap();
        check_pilot_admission(&root.join("pack.json"), &path).unwrap()
    }

    fn edit_pack(&self, edit: impl FnOnce(&mut Value)) {
        let path = self.root.path().join("pack.json");
        let mut pack: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        edit(&mut pack);
        std::fs::write(path, serde_json::to_vec(&pack).unwrap()).unwrap();
    }

    fn import(&self, artifact: &Value, manifest: &Value) -> Result<Value, Error> {
        let root = self.root.path();
        let artifact_path = root.join("artifact.json");
        let manifest_path = root.join("manifest.json");
        std::fs::write(&artifact_path, artifact.to_string()).unwrap();
        std::fs::write(&manifest_path, manifest.to_string()).unwrap();
        import_task_pack(
            &root.join("pack.json"),
            &artifact_path,
            &manifest_path,
            &root.join("quarantine"),
        )
    }
}

#[test]
fn pilot_holds_copies_under_other_problem_ids() {
    let fixture = ImportFixture::new();
    let heldout = chain_problem(8, 1);
    assert_ne!(fixture.problem.problem_id, heldout.problem_id);
    assert_eq!(
        fixture.check_pilot(std::slice::from_ref(&heldout)),
        PilotAdmission::HeldOutOverlap
    );

    fixture.edit_pack(|pack| {
        let question = &mut pack["dialogue"]["turns"][1]["content"];
        *question = json!(question.as_str().unwrap().replace("h'(1).", "h'(+001.00)."));
    });
    assert_eq!(
        fixture.check_pilot(&[heldout]),
        PilotAdmission::HeldOutOverlap
    );

    assert_eq!(
        fixture.check_pilot(&[chain_problem(9, 2)]),
        PilotAdmission::NoTypedOverlap
    );
}

#[test]
fn unsupported_pilot_rows_are_held_even_with_a_valid_reference() {
    let heldout = [chain_problem(8, 2)];
    let fixture = ImportFixture::new();
    fixture.edit_pack(|pack| {
        let question = &mut pack["dialogue"]["turns"][1]["content"];
        *question = json!(question.as_str().unwrap().replace("p(q(x))", "p[q(x)]"));
    });
    assert_eq!(fixture.check_pilot(&heldout), PilotAdmission::Unverified);

    let fixture = ImportFixture::new();
    fixture.edit_pack(|pack| {
        assert!(
            pack["problem"]
                .as_object_mut()
                .unwrap()
                .remove("verification")
                .is_some()
        );
    });
    assert_eq!(fixture.check_pilot(&heldout), PilotAdmission::Unverified);
}

#[test]
fn invalid_dialogue_shape_cannot_report_no_typed_overlap() {
    let heldout = [chain_problem(8, 2)];
    let fixture = ImportFixture::new();
    fixture.edit_pack(|pack| pack["dialogue"]["schema_version"] = json!(999));
    assert_eq!(fixture.check_pilot(&heldout), PilotAdmission::Unverified);

    let fixture = ImportFixture::new();
    fixture.edit_pack(|pack| {
        pack["dialogue"]["turns"].as_array_mut().unwrap().remove(0);
    });
    assert_eq!(fixture.check_pilot(&heldout), PilotAdmission::Unverified);
}

#[test]
fn malformed_reference_cannot_hide_a_verified_overlap() {
    let fixture = ImportFixture::new();
    let root = fixture.root.path();
    let heldout = root.join("mixed-heldout.json");
    let copy = chain_problem(8, 1);
    std::fs::write(&heldout, json!([{}, copy]).to_string()).unwrap();
    assert_eq!(
        check_pilot_admission(&root.join("pack.json"), &heldout).unwrap(),
        PilotAdmission::HeldOutOverlap
    );

    let invalid = serde_json::to_string(&copy).unwrap().replace(
        r#""schema_version":1"#,
        r#""schema_version":1,"schema_version":1"#,
    );
    std::fs::write(&heldout, format!("[{invalid}]")).unwrap();
    assert_eq!(
        check_pilot_admission(&root.join("pack.json"), &heldout).unwrap(),
        PilotAdmission::Unverified
    );
}

#[test]
fn pilot_holds_when_typed_reference_coverage_cannot_be_checked() {
    let fixture = ImportFixture::new();
    assert_eq!(fixture.check_pilot(&[]), PilotAdmission::Unverified);
    let mut unsupported = chain_problem(8, 2);
    unsupported.statement = "Compute the derivative of the composition.".into();
    assert_eq!(
        fixture.check_pilot(&[chain_problem(9, 3), unsupported.clone()]),
        PilotAdmission::Unverified
    );
    let overlap = chain_problem(10, 1);
    assert_eq!(
        fixture.check_pilot(&[unsupported.clone(), overlap.clone()]),
        PilotAdmission::HeldOutOverlap
    );
    assert_eq!(
        fixture.check_pilot(&[overlap, unsupported]),
        PilotAdmission::HeldOutOverlap
    );
}

#[test]
fn baseline_refuses_forged_student_turns_and_teacher_generators() {
    let (problem, spec, mut row) = baseline();
    let mut forged = row.clone();
    forged.turns[1].content = "An invented student attempt.".into();
    assert!(validate_baseline(&problem, &spec, &forged).is_err());
    for name in ["mock_teacher_surface", "deferred_teacher_surface"] {
        row.provenance.generator.as_mut().unwrap().name = name.into();
        assert!(validate_baseline(&problem, &spec, &row).is_err(), "{name}");
    }
}

#[test]
fn import_rejects_wrong_selection_and_ineligible_turns() {
    let fixture = ImportFixture::new();
    let mut replacements = fixture.artifact["replacements"].as_array().unwrap().clone();
    replacements.push(json!({"turn_index": 1, "content": "Try this."}));
    for (field, invalid) in [
        ("model", json!("Kimi K3.1 Pro")),
        ("model", json!("Auto")),
        ("channel", json!("openrouter")),
        ("replacements", json!(replacements)),
    ] {
        let mut artifact = fixture.artifact.clone();
        artifact[field] = invalid;
        let mut manifest = fixture.manifest.clone();
        manifest["artifact_sha256"] = json!(sha256(artifact.to_string().as_bytes()));
        let error = fixture.import(&artifact, &manifest).unwrap_err();
        if field == "replacements" {
            assert!(error.to_string().contains("eligible turn"), "{error}");
        }
    }
    assert!(!fixture.root.path().join("quarantine").exists());
}

#[test]
fn import_rejects_invalid_timestamps_and_hashes() {
    let fixture = ImportFixture::new();
    for (field, invalid) in [
        ("recorded_at", ""),
        ("recorded_at", "2026"),
        ("recorded_at", "yesterday"),
        ("recorded_at", "2026-02-30T00:00:00Z"),
        ("artifact_sha256", "mismatch"),
    ] {
        let mut manifest = fixture.manifest.clone();
        manifest[field] = json!(invalid);
        assert!(
            fixture.import(&fixture.artifact, &manifest).is_err(),
            "{field}"
        );
    }
}

#[test]
fn import_applies_each_replacement_and_retains_evidence() {
    let fixture = ImportFixture::new();
    let report = fixture
        .import(&fixture.artifact, &fixture.manifest)
        .unwrap();
    let out = fixture.root.path().join("quarantine");
    let envelope: Value =
        serde_json::from_slice(&std::fs::read(out.join("candidate.json")).unwrap()).unwrap();
    let candidate = DialogueRow::from_value(envelope["dialogue"].clone()).unwrap();
    for index in [0, 1, 3, 5, 6] {
        assert_eq!(candidate.turns[index], fixture.row.turns[index]);
    }
    for replacement in fixture.artifact["replacements"].as_array().unwrap() {
        let index = replacement["turn_index"].as_u64().unwrap() as usize;
        assert_eq!(candidate.turns[index].content, replacement["content"]);
    }
    assert_eq!(candidate.misconceptions, fixture.row.misconceptions);
    assert_eq!(report["export"], "blocked");
    let source = &report["teacher_source"];
    for field in [
        "model",
        "channel",
        "thread_id",
        "run_id",
        "recorded_at",
        "serving_provider",
        "served_revision",
        "task_pack_sha256",
        "artifact_sha256",
    ] {
        assert_eq!(source[field], fixture.manifest[field], "{field}");
    }
    assert_eq!(
        source["manifest_sha256"],
        sha256(fixture.manifest.to_string().as_bytes())
    );
    assert_eq!(
        read(&out.join("returned-artifact.json")).unwrap(),
        fixture.artifact.to_string()
    );
}

#[test]
fn assembly_quarantines_artifacts_even_if_the_nested_row_is_relabelled() {
    let fixture = ImportFixture::new();
    let report = fixture
        .import(&fixture.artifact, &fixture.manifest)
        .unwrap();
    let root = fixture.root.path();
    let candidate_path = root.join("quarantine/candidate.json");
    let mut edited: Value =
        serde_json::from_str(&std::fs::read_to_string(&candidate_path).unwrap()).unwrap();
    edited["dialogue"]["provenance"] = serde_json::to_value(&fixture.row.provenance).unwrap();
    let edited_path = root.join("edited.json");
    write_new(&edited_path, &edited).unwrap();
    let heldout = root.join("heldout");
    std::fs::create_dir(&heldout).unwrap();
    let release = root.join("release");
    let problem_jsonl = root.join("problems.jsonl");
    std::fs::write(
        &problem_jsonl,
        serde_json::to_vec(&fixture.problem).unwrap(),
    )
    .unwrap();
    let build = tutor_build::build(&tutor_build::BuildConfig {
        family: "fixture".into(),
        release: "v1".into(),
        rows: vec![candidate_path, edited_path],
        problems: Some(problem_jsonl),
        heldout_dir: heldout,
        out_dir: release.clone(),
        previous_manifest: None,
    })
    .unwrap();
    assert_eq!((build.accepted, build.rejected), (0, 2));
    let rejected = std::fs::read_to_string(release.join("rejected/rejected.jsonl")).unwrap();
    let entries: Vec<Value> = rejected
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    for entry in &entries {
        assert_eq!(entry["code"], "teacher_admission_blocked");
    }
    assert!(entries.iter().any(|entry| {
        entry["row"]["dialogue"]["provenance"]["teacher_source"] == report["teacher_source"]
    }));
}

#[test]
fn roster_requires_exact_displayed_labels() {
    for label in [
        "DeepSeek V4.1 Flash 1214",
        "DeepSeek V4.1 Flash",
        "DeepSeek V4 Pro",
        "DeepSeek V4 Flash",
        "Kimi K3.1 Pro",
        "Kimi K3",
        "Kimi K2.6",
        "Mistral Large 4",
    ] {
        let model: HyperagentModel = serde_json::from_value(json!(label)).unwrap();
        assert_eq!(serde_json::to_value(model).unwrap(), label);
    }
    for label in [
        "Auto",
        "Fallback",
        "Kimi K3 / Kimi K2.6",
        "Kimi K3 ",
        "Unknown",
        "MiMo V2.6 Flash",
        "deepseek/deepseek-v4.1-flash-1017",
    ] {
        assert!(
            serde_json::from_value::<HyperagentModel>(json!(label)).is_err(),
            "{label}"
        );
    }
}

#[test]
fn positional_difficulty_in_heldout_reference_is_unverified() {
    let fixture = ImportFixture::new();
    let root = fixture.root.path();
    let heldout = root.join("positional-heldout.json");
    let mut reference = serde_json::to_value(chain_problem(8, 2)).unwrap();
    reference["difficulty"] = json!([2, 9, 5]);
    std::fs::write(&heldout, json!([reference]).to_string()).unwrap();
    assert_eq!(
        check_pilot_admission(&root.join("pack.json"), &heldout).unwrap(),
        PilotAdmission::Unverified
    );
}

#[test]
fn positional_difficulty_in_candidate_is_unverified() {
    let fixture = ImportFixture::new();
    fixture.edit_pack(|pack| pack["problem"]["difficulty"] = json!([2, 9, 5]));
    assert_eq!(
        fixture.check_pilot(&[chain_problem(8, 2)]),
        PilotAdmission::Unverified
    );
}

#[test]
fn malformed_original_dialogue_is_unverified() {
    let fixture = ImportFixture::new();
    let path = fixture.root.path().join("pack.json");
    let original = std::fs::read_to_string(&path).unwrap();
    let heldout = [chain_problem(8, 2)];
    let mut positional: Value = serde_json::from_str(&original).unwrap();
    positional["dialogue"]["provenance"]["generator"] = json!(["fixture", 1]);

    for input in [
        positional.to_string(),
        original.replace(
            r#""name": "fixture","#,
            r#""name": "fixture", "name": "fixture","#,
        ),
    ] {
        assert_ne!(input, original);
        std::fs::write(&path, input).unwrap();
        assert_eq!(fixture.check_pilot(&heldout), PilotAdmission::Unverified);
    }
}
