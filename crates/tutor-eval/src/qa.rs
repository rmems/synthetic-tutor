//! Human QA queue: deterministic sampling, recorded verdicts, and per-objective rates.
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::definition::{Definition, Objective};
use crate::{Error, invalid, sha256_file, sha256_hex};

/// Default pilot QA sample requirement from issue #20.
pub const DEFAULT_SAMPLE: usize = 30;

/// Reviewer verdict for one sampled item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Item passed every objective criterion.
    Pass,
    /// Item has at least one defect and must feed back into a new version.
    Fail,
}

/// Rubric criteria for an objective. Mirrors `evals/rubric.md`.
pub fn criteria_for(objective: Objective) -> &'static [&'static str] {
    match objective {
        Objective::Sft => &[
            "diagnosis_correct",
            "no_answer_dumping",
            "graded_targeted_hint",
            "correct_final_confirmation",
            "appropriate_followup",
        ],
        Objective::Cpt => &[
            "worked_steps_correct",
            "assumptions_explicit",
            "source_support",
            "no_unverified_claims",
        ],
    }
}

/// A QA queue for one family and one objective. Never reused across objectives.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QaQueue {
    /// Queue format version (currently 1).
    pub schema_version: u32,
    /// Objective being reviewed.
    pub objective: Objective,
    /// Dataset family being reviewed.
    pub family: String,
    /// Frozen evaluation definition version this queue belongs to.
    pub definition_version: String,
    /// Scorer/rubric version this queue belongs to.
    pub scorer_version: String,
    /// Number of sampled items required before the queue can pass.
    pub required_sample: usize,
    /// Source row files with their SHA-256 digests.
    pub sources: Vec<SourceDigest>,
    /// Sampled items in deterministic review order.
    pub items: Vec<QaItem>,
}

/// Digest of a source row file selected into the queue.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceDigest {
    /// Path as given to `qa init`.
    pub path: String,
    /// SHA-256 of the file bytes.
    pub sha256: String,
}

/// One sampled QA item.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QaItem {
    /// Export `row_id`.
    pub item_id: String,
    /// Curriculum topic.
    pub topic: String,
    /// `correction` or `confirmation`.
    pub row_type: String,
    /// Primary misconception label, or `none`.
    pub misconception: String,
    /// Deterministic review order (0-based).
    pub review_order: usize,
    /// Recorded verdict, absent until reviewed.
    #[serde(default)]
    pub verdict: Option<QaVerdict>,
}

/// Review verdict recorded for one item.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QaVerdict {
    /// Reviewer or independent review run identifier.
    pub reviewer: String,
    /// Overall pass/fail.
    pub result: Verdict,
    /// Every objective criterion marked true/false.
    pub checks: BTreeMap<String, bool>,
    /// Defect reason codes for a failing item.
    pub defects: Vec<String>,
    /// Optional reviewer notes.
    #[serde(default)]
    pub notes: String,
}

/// Queue-level outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QaStatus {
    /// Fewer than `required_sample` verdicts are recorded.
    Pending,
    /// Required sample reviewed with zero failed items.
    Passed,
    /// Required sample reviewed and at least one item failed.
    DefectsFound,
}

/// Aggregated QA rates for one family/objective queue.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QaSummary {
    /// Summary format version.
    pub schema_version: u32,
    /// Objective reviewed.
    pub objective: Objective,
    /// Family reviewed.
    pub family: String,
    /// Required sample size.
    pub required_sample: usize,
    /// Number of sampled items.
    pub sampled: usize,
    /// Number of recorded verdicts.
    pub reviewed: usize,
    /// Passed item count.
    pub passed: usize,
    /// Failed item count.
    pub failed: usize,
    /// Pass rate over reviewed items, or null when nothing is reviewed yet.
    pub pass_rate: Option<f64>,
    /// Queue status.
    pub status: QaStatus,
    /// Failed-item counts per defect reason.
    pub defects_by_reason: BTreeMap<String, usize>,
    /// Failed-item rate per defect reason over reviewed items.
    pub defect_rates_by_reason: BTreeMap<String, f64>,
    /// Failure rate for each criterion check over reviewed items.
    pub check_failure_rates: BTreeMap<String, f64>,
}

/// Build a deterministic QA queue for one family and objective.
///
/// Rows are read from export JSONL files (`row_id`, `row_type`, `topic`,
/// `provenance.taxonomy_id`) or dialogue rows (`misconceptions`). The sample
/// is the first `sample_size` rows under SHA-256 of `seed:item_id`.
///
/// # Errors
/// Fails when rows are malformed, the sample size is zero or larger than the
/// candidate count, or the files cannot be read.
pub fn init_queue(
    definition: &Definition,
    family: &str,
    rows: &[std::path::PathBuf],
    sample_size: usize,
    seed: u64,
) -> Result<QaQueue, Error> {
    if family.trim().is_empty() {
        return Err(invalid("qa_family: family is required"));
    }
    if sample_size == 0 {
        return Err(invalid("qa_sample: sample size must be positive"));
    }
    if rows.is_empty() {
        return Err(invalid("qa_rows: at least one rows file is required"));
    }
    let mut sources = Vec::new();
    let mut candidates: Vec<QaItem> = Vec::new();
    let mut seen = HashSet::new();
    for path in rows {
        let (sha256, _) = sha256_file(path)?;
        sources.push(SourceDigest {
            path: path.display().to_string(),
            sha256,
        });
        let text = std::fs::read_to_string(path).map_err(|source| Error::Io {
            path: path.clone(),
            source,
        })?;
        for (index, line) in text.lines().filter(|l| !l.trim().is_empty()).enumerate() {
            let value: serde_json::Value =
                serde_json::from_str(line).map_err(|source| Error::Json {
                    path: path.clone(),
                    source,
                })?;
            let item_id = value
                .get("row_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    invalid(format!(
                        "qa_row: {} line {} has no row_id",
                        path.display(),
                        index + 1
                    ))
                })?;
            if !seen.insert(item_id.to_owned()) {
                return Err(invalid(format!(
                    "qa_duplicate_row: {item_id} appears more than once"
                )));
            }
            let topic = value
                .get("topic")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            let row_type = value
                .get("row_type")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            let misconception = value
                .get("provenance")
                .and_then(|p| p.get("taxonomy_id"))
                .and_then(|v| v.as_str())
                .map(str::to_owned)
                .or_else(|| {
                    value
                        .get("misconceptions")
                        .and_then(|v| v.as_array())
                        .and_then(|a| a.first())
                        .and_then(|v| v.as_str())
                        .map(str::to_owned)
                })
                .unwrap_or_else(|| "none".to_owned());
            candidates.push(QaItem {
                item_id: item_id.to_owned(),
                topic,
                row_type,
                misconception,
                review_order: 0,
                verdict: None,
            });
        }
    }
    if candidates.len() < sample_size {
        return Err(invalid(format!(
            "qa_sample_size: {} candidates available, {sample_size} requested",
            candidates.len()
        )));
    }
    let mut ranked: Vec<(String, QaItem)> = candidates
        .into_iter()
        .map(|item| {
            let key = sha256_hex(format!("{seed}:{}", item.item_id).as_bytes());
            (key, item)
        })
        .collect();
    ranked.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.item_id.cmp(&b.1.item_id)));
    let mut items: Vec<QaItem> = ranked
        .into_iter()
        .take(sample_size)
        .map(|(_, item)| item)
        .collect();
    for (order, item) in items.iter_mut().enumerate() {
        item.review_order = order;
    }
    Ok(QaQueue {
        schema_version: 1,
        objective: definition.objective,
        family: family.to_owned(),
        definition_version: definition.version.clone(),
        scorer_version: definition.scorer_version.clone(),
        required_sample: sample_size,
        sources,
        items,
    })
}

/// Record one reviewer verdict in a queue.
///
/// # Errors
/// Fails when the item is unknown, already has a verdict, carries unknown or
/// missing criteria for the queue's objective, or has an inconsistent verdict.
pub fn record_verdict(queue: &mut QaQueue, item_id: &str, verdict: QaVerdict) -> Result<(), Error> {
    if verdict.reviewer.trim().is_empty() {
        return Err(invalid("qa_reviewer: reviewer is required"));
    }
    let expected: HashSet<&str> = criteria_for(queue.objective).iter().copied().collect();
    let recorded: HashSet<&str> = verdict.checks.keys().map(String::as_str).collect();
    if recorded != expected {
        return Err(invalid(format!(
            "qa_criteria: expected criteria {:?} for {}",
            criteria_for(queue.objective),
            queue.objective.as_str()
        )));
    }
    let all_true = verdict.checks.values().all(|ok| *ok);
    match verdict.result {
        Verdict::Pass => {
            if !all_true || !verdict.defects.is_empty() {
                return Err(invalid(
                    "qa_verdict_inconsistent: pass requires all checks true and no defects",
                ));
            }
        }
        Verdict::Fail => {
            if all_true && verdict.defects.is_empty() {
                return Err(invalid(
                    "qa_verdict_inconsistent: fail requires a failed check or a defect reason",
                ));
            }
            if verdict.defects.iter().any(|d| d.trim().is_empty()) {
                return Err(invalid("qa_defect: defect reasons must be non-empty"));
            }
        }
    }
    let item = queue
        .items
        .iter_mut()
        .find(|item| item.item_id == item_id)
        .ok_or_else(|| invalid(format!("qa_item_unknown: {item_id} is not in this queue")))?;
    if item.verdict.is_some() {
        return Err(invalid(format!(
            "qa_verdict_duplicate: {item_id} already has a verdict; feed defects into a new version"
        )));
    }
    item.verdict = Some(verdict);
    Ok(())
}

/// Aggregate QA rates and status for a queue.
///
/// # Errors
/// Currently infallible; returns a result for forward compatibility.
pub fn summarize(queue: &QaQueue) -> Result<QaSummary, Error> {
    let reviewed_items: Vec<&QaVerdict> = queue
        .items
        .iter()
        .filter_map(|item| item.verdict.as_ref())
        .collect();
    let reviewed = reviewed_items.len();
    let passed = reviewed_items
        .iter()
        .filter(|v| v.result == Verdict::Pass)
        .count();
    let failed = reviewed - passed;
    let mut defects_by_reason: BTreeMap<String, usize> = BTreeMap::new();
    let mut check_failures: BTreeMap<String, usize> = BTreeMap::new();
    for criterion in criteria_for(queue.objective) {
        check_failures.insert((*criterion).to_owned(), 0);
    }
    for verdict in &reviewed_items {
        for defect in &verdict.defects {
            *defects_by_reason.entry(defect.clone()).or_insert(0) += 1;
        }
        for (criterion, ok) in &verdict.checks {
            if !ok {
                *check_failures.entry(criterion.clone()).or_insert(0) += 1;
            }
        }
    }
    let rate = |count: usize| -> Option<f64> {
        if reviewed == 0 {
            None
        } else {
            Some(count as f64 / reviewed as f64)
        }
    };
    let defect_rates_by_reason = defects_by_reason
        .iter()
        .map(|(reason, count)| (reason.clone(), *count as f64 / reviewed.max(1) as f64))
        .collect();
    let check_failure_rates = check_failures
        .iter()
        .map(|(criterion, count)| (criterion.clone(), *count as f64 / reviewed.max(1) as f64))
        .collect();
    let status = if reviewed < queue.required_sample {
        QaStatus::Pending
    } else if failed == 0 {
        QaStatus::Passed
    } else {
        QaStatus::DefectsFound
    };
    Ok(QaSummary {
        schema_version: 1,
        objective: queue.objective,
        family: queue.family.clone(),
        required_sample: queue.required_sample,
        sampled: queue.items.len(),
        reviewed,
        passed,
        failed,
        pass_rate: rate(passed),
        status,
        defects_by_reason,
        defect_rates_by_reason,
        check_failure_rates,
    })
}

/// Validate that a parsed queue is internally consistent.
///
/// # Errors
/// Fails for wrong schema version, empty identity, or duplicate item IDs.
pub fn validate_queue(queue: &QaQueue) -> Result<(), Error> {
    if queue.schema_version != 1 {
        return Err(invalid("qa_schema_version: unsupported queue schema"));
    }
    if queue.family.trim().is_empty() || queue.definition_version.trim().is_empty() {
        return Err(invalid(
            "qa_identity: family and definition_version are required",
        ));
    }
    if queue.required_sample == 0 {
        return Err(invalid("qa_required_sample: must be positive"));
    }
    let mut seen = HashSet::new();
    for item in &queue.items {
        if !seen.insert(item.item_id.as_str()) {
            return Err(invalid(format!(
                "qa_duplicate_item: {} appears twice",
                item.item_id
            )));
        }
    }
    Ok(())
}

/// Load and validate a QA queue file.
///
/// # Errors
/// Fails when the file cannot be read, parsed, or validated.
pub fn load_queue(path: &Path) -> Result<QaQueue, Error> {
    let queue: QaQueue = crate::read_json(path)?;
    validate_queue(&queue)?;
    Ok(queue)
}
