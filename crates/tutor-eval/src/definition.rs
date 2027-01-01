//! Frozen per-objective evaluation definitions and cross-objective leakage checks.
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{Error, invalid, read_json};

/// Evaluation objective. CPT and SFT are evaluated and released separately.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Objective {
    /// Tutoring dialogues: how the model responds to a learner.
    Sft,
    /// Continued-pretraining documents: subject understanding.
    Cpt,
}

impl Objective {
    /// Lowercase objective name used in JSON and directory names.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sft => "sft",
            Self::Cpt => "cpt",
        }
    }

    /// Parse `sft` or `cpt`.
    ///
    /// # Errors
    /// Returns an error for any other spelling.
    pub fn parse(value: &str) -> Result<Self, Error> {
        match value {
            "sft" => Ok(Self::Sft),
            "cpt" => Ok(Self::Cpt),
            other => Err(invalid(format!(
                "unknown objective {other:?}; expected sft or cpt"
            ))),
        }
    }
}

/// Whether a definition has frozen inputs available or is waiting for them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DefinitionStatus {
    /// Inputs, tasks, scorer, decoding and thresholds are frozen and present.
    Ready,
    /// Definition is frozen but the objective's held-out inputs do not exist yet.
    PendingInputs,
}

/// A frozen evaluation definition.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    /// Definition format version (currently 1).
    pub schema_version: u32,
    /// Objective this definition evaluates.
    pub objective: Objective,
    /// Frozen definition version, e.g. `sft-v1`.
    pub version: String,
    /// Whether held-out inputs are available.
    pub status: DefinitionStatus,
    /// Why a definition is pending, when it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_reason: Option<String>,
    /// Version of the scoring rubric in `evals/rubric.md`.
    pub scorer_version: String,
    /// Frozen decoding parameters used for every evaluated model.
    pub decoding: Decoding,
    /// Frozen pass thresholds by metric name.
    pub thresholds: BTreeMap<String, f64>,
    /// Named baseline model and exact revision, when recorded.
    pub baseline: Baseline,
    /// Frozen held-out sources with their task IDs.
    pub sources: Vec<Source>,
}

/// Frozen decoding settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Decoding {
    /// Sampling temperature.
    pub temperature: f64,
    /// Nucleus sampling probability.
    pub top_p: f64,
    /// Maximum generated tokens per response.
    pub max_new_tokens: u32,
    /// Deterministic sampling seed.
    pub seed: u64,
}

/// Named baseline model and optionally its exact revision.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Baseline {
    /// Model identifier, e.g. `google/gemma-4-E2B`.
    pub model: String,
    /// Exact checkpoint revision, absent until recorded.
    #[serde(default)]
    pub revision: Option<String>,
}

/// One frozen held-out source file and its task IDs.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    /// Repository-relative path of the frozen held-out JSONL file.
    pub path: String,
    /// Frozen SHA-256 of the file bytes.
    pub sha256: String,
    /// Partition used for reporting (`test`; selection uses `validation`).
    pub split: String,
    /// Frozen task IDs in this source.
    pub tasks: Vec<Task>,
}

/// One frozen evaluation task.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    /// Stable task ID, unique across both objectives.
    pub task_id: String,
    /// Curriculum topic.
    pub topic: String,
}

/// Load one definition from a JSON file.
///
/// # Errors
/// Returns an error when the file cannot be read or parsed.
pub fn load_definition(path: &Path) -> Result<Definition, Error> {
    read_json(path)
}

/// Validate a definition, checking frozen file hashes and task IDs when ready.
///
/// # Errors
/// Returns an error for malformed fields, missing sources, hash mismatches, or
/// task IDs that do not match the frozen source file.
pub fn validate_definition(definition: &Definition, root: &Path) -> Result<(), Error> {
    if definition.schema_version != 1 {
        return Err(invalid(format!(
            "definition_schema_version: unsupported {}",
            definition.schema_version
        )));
    }
    if definition.version.trim().is_empty() || definition.scorer_version.trim().is_empty() {
        return Err(invalid(
            "definition_identity: version and scorer_version are required",
        ));
    }
    if definition.thresholds.is_empty() {
        return Err(invalid(
            "definition_thresholds: at least one frozen threshold is required",
        ));
    }
    if !(0.0..=2.0).contains(&definition.decoding.temperature)
        || !(0.0..=1.0).contains(&definition.decoding.top_p)
        || definition.decoding.max_new_tokens == 0
    {
        return Err(invalid(
            "definition_decoding: decoding parameters are out of range",
        ));
    }
    if definition.baseline.model.trim().is_empty() {
        return Err(invalid(
            "definition_baseline: named baseline model is required",
        ));
    }
    match definition.status {
        DefinitionStatus::Ready => {
            if definition.sources.is_empty() {
                return Err(invalid(
                    "definition_sources: ready definition requires a frozen source",
                ));
            }
        }
        DefinitionStatus::PendingInputs => {
            if definition
                .pending_reason
                .as_deref()
                .unwrap_or("")
                .trim()
                .is_empty()
            {
                return Err(invalid(
                    "definition_pending: pending definition requires a reason",
                ));
            }
            if !definition.sources.is_empty() {
                return Err(invalid(
                    "definition_pending: pending definition must not claim frozen sources",
                ));
            }
        }
    }
    let mut task_ids = std::collections::HashSet::new();
    for source in &definition.sources {
        if source.sha256.len() != 64 || !source.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(invalid(format!(
                "definition_source_hash: {} does not carry a SHA-256",
                source.path
            )));
        }
        if source.tasks.is_empty() {
            return Err(invalid(format!(
                "definition_source_tasks: {} has no frozen tasks",
                source.path
            )));
        }
        for task in &source.tasks {
            if !task_ids.insert(task.task_id.clone()) {
                return Err(invalid(format!(
                    "definition_duplicate_task: task {} appears more than once",
                    task.task_id
                )));
            }
        }
        let path = root.join(&source.path);
        let (hash, _) = crate::sha256_file(&path)?;
        if hash != source.sha256 {
            return Err(invalid(format!(
                "definition_source_changed: {} has sha256 {hash}, frozen {}",
                source.path, source.sha256
            )));
        }
        let text = std::fs::read_to_string(&path).map_err(|source_error| Error::Io {
            path: path.clone(),
            source: source_error,
        })?;
        let mut found = BTreeMap::new();
        for (index, line) in text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .enumerate()
        {
            let value: serde_json::Value =
                serde_json::from_str(line).map_err(|source_error| Error::Json {
                    path: path.clone(),
                    source: source_error,
                })?;
            let id = value
                .get("problem_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    invalid(format!(
                        "definition_source_record: {} line {} has no problem_id",
                        source.path,
                        index + 1
                    ))
                })?;
            let topic = value.get("topic").and_then(|v| v.as_str()).ok_or_else(|| {
                invalid(format!(
                    "definition_source_record: {} line {} has no topic",
                    source.path,
                    index + 1
                ))
            })?;
            found.insert(id.to_owned(), topic.to_owned());
        }
        if found.len() != source.tasks.len() {
            return Err(invalid(format!(
                "definition_source_tasks: {} has {} records but {} frozen tasks",
                source.path,
                found.len(),
                source.tasks.len()
            )));
        }
        for task in &source.tasks {
            match found.get(&task.task_id) {
                Some(topic) if topic == &task.topic => {}
                Some(_) => {
                    return Err(invalid(format!(
                        "definition_task_topic: task {} topic does not match frozen source",
                        task.task_id
                    )));
                }
                None => {
                    return Err(invalid(format!(
                        "definition_task_missing: task {} is not in {}",
                        task.task_id, source.path
                    )));
                }
            }
        }
    }
    Ok(())
}

/// Validate a set of definitions and reject cross-objective leakage.
///
/// A task ID or held-out source may belong to only one objective. A release for
/// one objective cannot reuse the other objective's held-out tasks or source.
///
/// # Errors
/// Returns an error when an objective is duplicated, a task ID or source is
/// shared across objectives, or two definitions report the same objective.
pub fn validate_definition_set(definitions: &[Definition]) -> Result<(), Error> {
    let mut seen_objectives: HashMap<Objective, &str> = HashMap::new();
    let mut task_owner: HashMap<&str, (Objective, &str)> = HashMap::new();
    let mut source_owner: HashMap<&str, (Objective, &str)> = HashMap::new();
    for definition in definitions {
        if let Some(previous) = seen_objectives.insert(definition.objective, &definition.version) {
            return Err(invalid(format!(
                "cross_objective_duplicate: objectives {} and {} both evaluate {}",
                previous,
                definition.version,
                definition.objective.as_str()
            )));
        }
        for source in &definition.sources {
            for identity in [source.path.as_str(), source.sha256.as_str()] {
                if let Some((owner, version)) = source_owner.get(identity) {
                    if *owner != definition.objective {
                        return Err(invalid(format!(
                            "cross_objective_leakage: source {} is shared by {} and {}",
                            identity, version, definition.version
                        )));
                    }
                } else {
                    source_owner.insert(identity, (definition.objective, &definition.version));
                }
            }
            for task in &source.tasks {
                if let Some((owner, version)) = task_owner.get(task.task_id.as_str()) {
                    if *owner != definition.objective {
                        return Err(invalid(format!(
                            "cross_objective_leakage: task {} appears in {} and {}",
                            task.task_id, version, definition.version
                        )));
                    }
                } else {
                    task_owner.insert(&task.task_id, (definition.objective, &definition.version));
                }
            }
        }
    }
    Ok(())
}
