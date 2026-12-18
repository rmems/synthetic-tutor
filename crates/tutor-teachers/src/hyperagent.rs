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
    let student_turns = row.turns.iter().filter(|turn| turn.role == Role::Student);
    if !student_turns.eq(attempt.student_turns.iter())
        || !row.misconceptions.iter().eq(attempt.misconception.iter())
        || row.provenance.taxonomy_version != attempt.provenance.taxonomy_version
    {
        return Err("baseline student turns and misconception must match simulator replay".into());
    }
    let eligible: BTreeSet<_> = row
        .turns
        .iter()
        .enumerate()
        .filter(|(_, turn)| {
            !turn.reveals_final_answer
                && (turn.kind == Some(TurnKind::Diagnosis)
                    || (turn.kind == Some(TurnKind::Hint) && turn.hint_level < Some(4)))
        })
        .map(|(index, _)| index)
        .collect();
    if eligible.is_empty() {
        return Err("baseline has no eligible diagnosis or hint turns".into());
    }
    Ok(eligible)
}

/// Export one verified, simulator-backed dialogue for offline wording review.
pub fn export_task_pack(
    model: HyperagentModel,
    problem: &Path,
    attempt_spec: &Path,
    dialogue: &Path,
    out: &Path,
) -> Result<(), Error> {
    let problem = Problem::from_json(&read(problem)?)?;
    let dialogue = DialogueRow::from_json(&read(dialogue)?)?;
    let attempt_spec = serde_json::from_str(&read(attempt_spec)?)?;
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

fn validate_manifest(
    pack: &TaskPack,
    pack_hash: &str,
    artifact: &ReturnedArtifact,
    artifact_hash: &str,
    manifest: &Manifest,
) -> Result<(), Error> {
    let expected = (VERSION, pack.channel, pack.model, pack_hash);
    if (
        manifest.version,
        manifest.channel,
        manifest.model,
        manifest.task_pack_sha256.as_str(),
    ) != expected
        || (
            artifact.version,
            artifact.channel,
            artifact.model,
            artifact.task_pack_sha256.as_str(),
        ) != expected
        || manifest.artifact_sha256 != artifact_hash
    {
        return Err(
            "task pack, artifact and manifest must agree on channel, exact model and hashes".into(),
        );
    }
    for field in [
        Some(manifest.recorded_at.as_str()),
        manifest.thread_id.as_deref(),
        manifest.run_id.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        if field.trim().is_empty() || field.len() > 512 || field.chars().any(char::is_control) {
            return Err("invalid recorded timestamp or thread/run identifier".into());
        }
    }
    Ok(())
}

fn apply_replacements(pack: &mut TaskPack, artifact: ReturnedArtifact) -> Result<(), Error> {
    let mut remaining = pack.eligible_turns.clone();
    for replacement in artifact.replacements {
        if !remaining.remove(&replacement.turn_index) {
            return Err("replacement must target an eligible turn exactly once".into());
        }
        if replacement.content.trim().is_empty() || replacement.content.len() > 4096 {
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
    let returned = serde_json::from_str(&artifact_bytes)?;
    let manifest: Manifest = serde_json::from_str(&manifest_bytes)?;
    if pack.version != VERSION
        || pack.instruction != INSTRUCTION
        || pack.eligible_turns
            != validate_baseline(&pack.problem, &pack.attempt_spec, &pack.dialogue)?
    {
        return Err("task pack does not match the current wording policy".into());
    }
    let task_pack_sha256 = sha256(pack_bytes.as_bytes());
    let artifact_sha256 = sha256(artifact_bytes.as_bytes());
    validate_manifest(
        &pack,
        &task_pack_sha256,
        &returned,
        &artifact_sha256,
        &manifest,
    )?;
    apply_replacements(&mut pack, returned)?;
    pack.dialogue.provenance.teacher_source = Some(TeacherProvenance::Hyperagent {
        model: pack.model,
        thread_id: manifest.thread_id,
        run_id: manifest.run_id,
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
        write_new(&staged.join("candidate.json"), &row)?;
        write_new(&staged.join("report.json"), &report)
    })?;
    Ok(report)
}

fn rights_evidence(model: HyperagentModel) -> Vec<String> {
    let mut evidence = vec![
        "docs/rights.md#4-direct-hyperagent--pending-per-model (RM-2500 picker record, 2026-12-17)".into(),
        "Pending: dated model and channel terms and written approval mapped to this exact model and repository for generation, training/distillation and redistribution".into(),
        "Serving provider and revision unresolved".into(),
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

    #[test]
    fn direct_pack_binds_exact_selection_and_preserves_quarantined_provenance() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let (problem, spec, row) = baseline();
        let problem_path = root.join("problem.json");
        let spec_path = root.join("spec.json");
        let row_path = root.join("row.json");
        let pack_path = root.join("pack.json");
        let artifact_path = root.join("artifact.json");
        let manifest_path = root.join("manifest.json");
        let out = root.join("quarantine");
        write_new(&problem_path, &problem).unwrap();
        write_new(&spec_path, &spec).unwrap();
        let mut forged = row.clone();
        forged.turns[1].content = "An invented student attempt.".into();
        assert!(validate_baseline(&problem, &spec, &forged).is_err());
        write_new(&row_path, &row).unwrap();
        export_task_pack(
            HyperagentModel::KimiK3,
            &problem_path,
            &spec_path,
            &row_path,
            &pack_path,
        )
        .unwrap();

        let pack_sha = sha256(&std::fs::read(&pack_path).unwrap());
        let mut artifact = json!({
            "version": 1, "channel": "hyperagent", "model": "Kimi K3",
            "task_pack_sha256": pack_sha,
            "replacements": [
                {"turn_index": 2, "content": "What factor should follow the outer derivative?"},
                {"turn_index": 4, "content": "Check the derivative of the inner function."}
            ]
        });
        let mut manifest = json!({
            "version": 1, "channel": "hyperagent", "model": "Kimi K3",
            "task_pack_sha256": pack_sha, "recorded_at": "2026-12-17T00:00:00Z",
            "thread_id": "fixture-thread", "run_id": "fixture-run"
        });
        let valid_artifact = artifact.clone();
        for (field, invalid) in [
            ("model", json!("Kimi K3.1 Pro")),
            ("model", json!("Auto")),
            ("channel", json!("openrouter")),
            (
                "replacements",
                json!([{"turn_index": 1, "content": "Try this."}]),
            ),
        ] {
            artifact[field] = invalid;
            std::fs::write(&artifact_path, artifact.to_string()).unwrap();
            manifest["artifact_sha256"] = json!(sha256(artifact.to_string().as_bytes()));
            std::fs::write(&manifest_path, manifest.to_string()).unwrap();
            assert!(import_task_pack(&pack_path, &artifact_path, &manifest_path, &out).is_err());
            assert!(!out.exists());
            artifact.clone_from(&valid_artifact);
        }
        std::fs::write(&artifact_path, artifact.to_string()).unwrap();
        assert!(import_task_pack(&pack_path, &artifact_path, &manifest_path, &out).is_err());
        manifest["artifact_sha256"] = json!(sha256(artifact.to_string().as_bytes()));
        std::fs::write(&manifest_path, manifest.to_string()).unwrap();
        let report = import_task_pack(&pack_path, &artifact_path, &manifest_path, &out).unwrap();
        let candidate_path = out.join("candidate.json");
        let candidate = DialogueRow::from_json(&read(&candidate_path).unwrap()).unwrap();
        let index = |i| &candidate.turns[i];
        for i in [0, 1, 3, 5, 6] {
            assert_eq!(index(i), &row.turns[i]);
        }
        assert_ne!(index(2), &row.turns[2]);
        assert_eq!(candidate.misconceptions, row.misconceptions);
        assert_eq!(report["export"], "blocked");
        assert_eq!(report["teacher_source"]["model"], "Kimi K3");
        assert_eq!(report["teacher_source"]["run_id"], "fixture-run");
        assert_eq!(report["teacher_source"]["task_pack_sha256"], pack_sha);
        assert_eq!(
            report["teacher_source"]["artifact_sha256"],
            manifest["artifact_sha256"]
        );
        assert_eq!(
            report["teacher_source"]["manifest_sha256"],
            sha256(manifest.to_string().as_bytes())
        );
        assert_eq!(
            std::fs::read(out.join("returned-artifact.json")).unwrap(),
            std::fs::read(&artifact_path).unwrap()
        );

        let heldout = root.join("heldout");
        std::fs::create_dir(&heldout).unwrap();
        let release = root.join("release");
        let problem_jsonl = root.join("problems.jsonl");
        std::fs::write(&problem_jsonl, serde_json::to_vec(&problem).unwrap()).unwrap();
        let build = tutor_build::build(&tutor_build::BuildConfig {
            family: "fixture".into(),
            release: "v1".into(),
            rows: vec![candidate_path],
            problems: Some(problem_jsonl),
            heldout_dir: heldout,
            out_dir: release.clone(),
            previous_manifest: None,
        })
        .unwrap();
        assert_eq!((build.accepted, build.rejected), (0, 1));
        let rejected: Value = serde_json::from_str(
            &std::fs::read_to_string(release.join("rejected/rejected.jsonl")).unwrap(),
        )
        .unwrap();
        assert_eq!(rejected["code"], "teacher_admission_blocked");
        assert_eq!(
            rejected["row"]["provenance"]["teacher_source"],
            report["teacher_source"]
        );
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
