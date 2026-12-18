//! Bounded offline task packs and quarantined imports for direct Hyperagent.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tutor_build::{checks, input::InputLine};
use tutor_generate::student::{AttemptSpec, simulate};
use tutor_schema::{
    DialogueRow, HyperagentModel, NamedVersion, Problem, Role, RowSource, TeacherProvenance,
    TurnKind, dialogue_json_schema,
};

use crate::handoff::{read, write_new};
use crate::{Error, sha256};

const VERSION: u32 = 1;
const INSTRUCTION: &str = "Rephrase only the listed diagnosis and hint turns. Keep their meaning and hint level. Preserve all mathematical claims and do not reveal the answer. Return JSON with version, channel, model, task_pack_sha256 and replacements (each with turn_index and content). Copy the selection exactly; use the SHA-256 of the original task-pack file. This pack is prepared offline and carries no run approval.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Channel {
    Hyperagent,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TaskPack {
    version: u32,
    channel: Channel,
    model: HyperagentModel,
    instruction: String,
    eligible_turns: BTreeSet<usize>,
    problem: Problem,
    attempt_spec: AttemptSpec,
    dialogue: DialogueRow,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReturnedArtifact {
    version: u32,
    channel: Channel,
    model: HyperagentModel,
    task_pack_sha256: String,
    replacements: Vec<Replacement>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Replacement {
    turn_index: usize,
    content: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    channel: Channel,
    model: HyperagentModel,
    task_pack_sha256: String,
    artifact_sha256: String,
    recorded_at: String,
    thread_id: Option<String>,
    run_id: Option<String>,
    serving_provider: Option<String>,
    served_revision: Option<String>,
}

fn validate_dialogue(row: &DialogueRow, problem: &Problem) -> Result<(), Error> {
    let index = BTreeMap::from([(problem.problem_id.clone(), problem.clone())]);
    let validator = jsonschema::validator_for(&dialogue_json_schema())?;
    let input = InputLine {
        file: "dialogue.json".into(),
        line: None,
        text: serde_json::to_string(row)?,
    };
    checks::check(&input, Some(&index), &validator, &mut HashSet::new())
        .map_err(|rejection| format!("dialogue validation failed: {}", rejection.code))?;
    Ok(())
}

fn validate_baseline(
    problem: &Problem,
    spec: &AttemptSpec,
    row: &DialogueRow,
) -> Result<BTreeSet<usize>, Error> {
    if row.provenance.source != RowSource::Generated {
        return Err("task packs require a procedural dialogue baseline".into());
    }
    validate_dialogue(row, problem)?;
    // The existing simulator independently replays problem verification.
    let attempt = simulate(problem, spec)?;
    validate_student_replay(row, &attempt)?;
    eligible_turns(row)
}

fn validate_student_replay(
    row: &DialogueRow,
    attempt: &tutor_schema::StudentAttempt,
) -> Result<(), Error> {
    let student_turns = row.turns.iter().filter(|turn| turn.role == Role::Student);
    if !student_turns.eq(attempt.student_turns.iter()) {
        return Err("baseline student turns must match simulator replay".into());
    }
    if !row.misconceptions.iter().eq(attempt.misconception.iter()) {
        return Err("baseline misconception must match simulator replay".into());
    }
    if row.provenance.taxonomy_version != attempt.provenance.taxonomy_version {
        return Err("baseline taxonomy version must match simulator replay".into());
    }
    Ok(())
}

fn eligible_turns(row: &DialogueRow) -> Result<BTreeSet<usize>, Error> {
    let eligible: BTreeSet<_> = row
        .turns
        .iter()
        .enumerate()
        .filter(|(_, turn)| eligible_turn(turn))
        .map(|(index, _)| index)
        .collect();
    if eligible.is_empty() {
        return Err("baseline has no eligible diagnosis or hint turns".into());
    }
    Ok(eligible)
}

fn eligible_turn(turn: &tutor_schema::Turn) -> bool {
    if turn.reveals_final_answer {
        return false;
    }
    match turn.kind {
        Some(TurnKind::Diagnosis) => true,
        Some(TurnKind::Hint) => turn.hint_level.is_some_and(|level| level < 4),
        _ => false,
    }
}

/// Local inputs for a task pack.
pub struct BaselinePaths<'a> {
    /// Verified problem JSON.
    pub problem: &'a Path,
    /// Simulator settings JSON.
    pub attempt_spec: &'a Path,
    /// Procedural dialogue JSON.
    pub dialogue: &'a Path,
}

/// Export one verified, simulator-backed dialogue for offline wording review.
pub fn export_task_pack(
    model: HyperagentModel,
    baseline: BaselinePaths<'_>,
    out: &Path,
) -> Result<(), Error> {
    let problem = Problem::from_json(&read(baseline.problem)?)?;
    let dialogue = DialogueRow::from_json(&read(baseline.dialogue)?)?;
    let attempt_spec = serde_json::from_str(&read(baseline.attempt_spec)?)?;
    let eligible_turns = validate_baseline(&problem, &attempt_spec, &dialogue)?;
    let pack = TaskPack {
        version: VERSION,
        channel: Channel::Hyperagent,
        model,
        instruction: INSTRUCTION.into(),
        eligible_turns,
        problem,
        attempt_spec,
        dialogue,
    };
    let bytes = serde_json::to_vec_pretty(&pack)?;
    if bytes.len() > crate::handoff::LIMIT as usize {
        return Err("task pack exceeds 64 KiB".into());
    }
    use std::io::Write;
    crate::publication::publish_file(out, |file| file.write_all(&bytes))
}

type Selection<'a> = (u32, Channel, HyperagentModel, &'a str);

impl Manifest {
    fn validate(&self, expected: Selection<'_>, artifact_hash: &str) -> Result<(), Error> {
        let selection = (
            self.version,
            self.channel,
            self.model,
            self.task_pack_sha256.as_str(),
        );
        if selection != expected {
            return Err(
                "manifest must match the task pack version, channel, model and hash".into(),
            );
        }
        if self.artifact_sha256 != artifact_hash {
            return Err("manifest artifact hash must match the returned artifact".into());
        }
        if !tutor_runlog::is_rfc3339_utc(&self.recorded_at) {
            return Err("recorded_at must be an RFC 3339 UTC timestamp".into());
        }
        for field in [
            &self.thread_id,
            &self.run_id,
            &self.serving_provider,
            &self.served_revision,
        ]
        .into_iter()
        .flatten()
        {
            validate_evidence_field(field)?;
        }
        Ok(())
    }
}

fn validate_evidence_field(field: &str) -> Result<(), Error> {
    let valid = [
        !field.trim().is_empty(),
        field.len() <= 512,
        !field.chars().any(char::is_control),
    ];
    if !valid.into_iter().all(|condition| condition) {
        return Err("invalid thread/run identifier, serving provider or served revision".into());
    }
    Ok(())
}

impl TaskPack {
    fn validate_policy(&self) -> Result<(), Error> {
        if (self.version, self.instruction.as_str()) != (VERSION, INSTRUCTION) {
            return Err("task pack does not match the current wording policy".into());
        }
        if self.eligible_turns
            != validate_baseline(&self.problem, &self.attempt_spec, &self.dialogue)?
        {
            return Err("task pack eligible turns do not match its procedural baseline".into());
        }
        Ok(())
    }
}

fn apply_replacements(pack: &mut TaskPack, artifact: ReturnedArtifact) -> Result<(), Error> {
    let mut remaining = pack.eligible_turns.clone();
    for replacement in artifact.replacements {
        if !remaining.remove(&replacement.turn_index) {
            return Err("replacement must target an eligible turn exactly once".into());
        }
        if replacement.content.trim().is_empty() {
            return Err("replacement wording must contain 1..4096 bytes".into());
        }
        if replacement.content.len() > 4096 {
            return Err("replacement wording must contain 1..4096 bytes".into());
        }
        pack.dialogue.turns[replacement.turn_index].content = replacement.content;
    }
    if !remaining.is_empty() {
        return Err("artifact must include wording for every eligible turn".into());
    }
    validate_dialogue(&pack.dialogue, &pack.problem)
}

/// Validate and retain original artifact bytes alongside a quarantined row.
/// Reported selection and run identifiers are operator evidence.
pub fn import_task_pack(
    task_pack: &Path,
    artifact: &Path,
    manifest: &Path,
    out: &Path,
) -> Result<Value, Error> {
    let pack_bytes = read(task_pack)?;
    let artifact_bytes = read(artifact)?;
    let manifest_bytes = read(manifest)?;
    let mut pack: TaskPack = serde_json::from_str(&pack_bytes)?;
    let returned: ReturnedArtifact = serde_json::from_str(&artifact_bytes)?;
    let manifest: Manifest = serde_json::from_str(&manifest_bytes)?;
    pack.validate_policy()?;
    let task_pack_sha256 = sha256(pack_bytes.as_bytes());
    let artifact_sha256 = sha256(artifact_bytes.as_bytes());
    let selection = (VERSION, pack.channel, pack.model, task_pack_sha256.as_str());
    if (
        returned.version,
        returned.channel,
        returned.model,
        returned.task_pack_sha256.as_str(),
    ) != selection
    {
        return Err(
            "returned artifact must match the task pack version, channel, model and hash".into(),
        );
    }
    manifest.validate(selection, &artifact_sha256)?;
    apply_replacements(&mut pack, returned)?;
    pack.dialogue.provenance.teacher_source = Some(TeacherProvenance::Hyperagent {
        model: pack.model,
        thread_id: manifest.thread_id,
        run_id: manifest.run_id,
        serving_provider: manifest.serving_provider,
        served_revision: manifest.served_revision,
        recorded_at: manifest.recorded_at,
        task_pack_sha256,
        artifact_sha256,
        manifest_sha256: sha256(manifest_bytes.as_bytes()),
        rights_evidence: rights_evidence(pack.model),
    });
    pack.dialogue.provenance.generator = Some(NamedVersion {
        name: "deferred_teacher_surface".into(),
        version: VERSION,
    });
    let row = pack.dialogue;
    let report = json!({
        "admitted": false,
        "training": "blocked",
        "export": "blocked",
        "admission_code": "teacher_admission_blocked",
        "teacher_source": row.provenance.teacher_source,
    });
    crate::publication::publish_artifacts(out, |staged| {
        std::fs::write(staged.join("task-pack.json"), pack_bytes)?;
        std::fs::write(staged.join("returned-artifact.json"), artifact_bytes)?;
        std::fs::write(staged.join("import-manifest.json"), manifest_bytes)?;
        let candidate = json!({
            "kind": tutor_schema::QUARANTINED_TEACHER_CANDIDATE,
            "dialogue": row,
        });
        write_new(&staged.join("candidate.json"), &candidate)?;
        write_new(&staged.join("report.json"), &report)
    })?;
    Ok(report)
}

fn rights_evidence(model: HyperagentModel) -> Vec<String> {
    let mut evidence = vec![
        "docs/rights.md#4-direct-hyperagent--pending-per-model (RM-2500 picker record, 2026-12-17)".into(),
        "Pending: dated model and channel terms and written approval mapped to this exact model and repository for generation, training/distillation and redistribution".into(),
        "Serving provider and revision require independent verification".into(),
    ];
    if model == HyperagentModel::DeepseekV41Flash {
        evidence.push("Prior written replies (2026-10-13 and 2026-11-30) recorded in rmems/synthetic-factory#186; exact coverage unresolved".into());
    }
    evidence
}

#[cfg(all(test, any(target_os = "linux", windows)))]
mod tests {
    use super::*;
    use tutor_schema::{MisconceptionId, Persistence};

    fn baseline() -> (Problem, AttemptSpec, DialogueRow) {
        let raw = json!({
            "schema_version": 1,
            "problem_id": "chain_rule_at_point/v1/seed-7",
            "topic": "calculus.derivatives.chain_rule",
            "generator": {"name": "chain_rule_at_point", "version": 1, "language": "julia",
                          "runtime_version": "fixture", "seed": 7},
            "statement": "For h(x) = (1 + 2x)^2, find h'(1).",
            "parameters": {"kind": "chain_rule_at_point", "outer": [0,0,1], "inner": [1,2], "point": 1},
            "difficulty": {"max_degree": 2, "coefficient_bound": 9, "point_bound": 5},
            "answer": {"kind": "integer", "value": 12},
            "steps": [
                {"kind": "evaluate_polynomial", "coefficients": [1,2], "point": 1, "value": 3},
                {"kind": "differentiate_polynomial", "input": [0,0,1], "output": [0,2]},
                {"kind": "differentiate_polynomial", "input": [1,2], "output": [2]},
                {"kind": "evaluate_polynomial", "coefficients": [0,2], "point": 3, "value": 6},
                {"kind": "evaluate_polynomial", "coefficients": [2], "point": 1, "value": 2},
                {"kind": "multiply", "factors": [6,2], "value": 12}
            ],
            "misconception_ids": ["derivatives.chain_rule"]
        });
        let problem = tutor_verify::verify(&Problem::from_value(raw).unwrap()).unwrap();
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
            serde_json::from_str(&read(&out.join("candidate.json")).unwrap()).unwrap();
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
        let mut edited: Value = serde_json::from_str(&read(&candidate_path).unwrap()).unwrap();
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
}
