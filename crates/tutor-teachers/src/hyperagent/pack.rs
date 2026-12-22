//! Procedural baseline validation and task-pack export.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use tutor_build::{checks, input::InputLine};
use tutor_generate::student::{AttemptSpec, simulate};
use tutor_schema::{
    DialogueRow, HyperagentModel, Problem, Role, RowSource, TurnKind, dialogue_json_schema,
};

use super::VERSION;
use crate::Error;
use crate::handoff::read;

const INSTRUCTION: &str = "Rephrase only the listed diagnosis and hint turns. Keep their meaning and hint level. Preserve all mathematical claims and do not reveal the answer. Return JSON with version, channel, model, task_pack_sha256 and replacements (each with turn_index and content). Copy the selection exactly; use the SHA-256 of the original task-pack file. This pack is prepared offline and carries no run approval.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Channel {
    Hyperagent,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TaskPack {
    pub(super) version: u32,
    pub(super) channel: Channel,
    pub(super) model: HyperagentModel,
    instruction: String,
    pub(super) eligible_turns: BTreeSet<usize>,
    pub(super) problem: Problem,
    attempt_spec: AttemptSpec,
    pub(super) dialogue: DialogueRow,
}

pub(super) fn validate_dialogue(row: &DialogueRow, problem: &Problem) -> Result<(), Error> {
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

pub(super) fn validate_baseline(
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

impl TaskPack {
    pub(super) fn validate_policy(&self) -> Result<(), Error> {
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
