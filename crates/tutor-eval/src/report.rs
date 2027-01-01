//! Per-objective validation reports and Hugging Face publication preflight.
use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::bundle::{VerifiedBundle, verify_bundle};
use crate::definition::{Baseline, Definition, DefinitionStatus, Objective};
use crate::qa::{QaQueue, QaStatus, QaSummary, summarize, validate_queue};
use crate::{Error, invalid};

/// Whether a measured evaluation result exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvalStatus {
    /// Evaluation inputs or baseline run are not ready; arm stays pending.
    Pending,
    /// Measured result with baseline revision and metrics recorded.
    Measured,
}

/// A separate evaluation report for one objective and family.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvalReport {
    /// Report format version (currently 1).
    pub schema_version: u32,
    /// Objective evaluated.
    pub objective: Objective,
    /// Family evaluated.
    pub family: String,
    /// Frozen evaluation definition version.
    pub definition_version: String,
    /// Scorer/rubric version.
    pub scorer_version: String,
    /// Named baseline model and exact checkpoint revision (when measured).
    pub baseline: Baseline,
    /// Whether results are pending or measured.
    pub status: EvalStatus,
    /// Metric name to measured value.
    #[serde(default)]
    pub metrics: BTreeMap<String, f64>,
    /// Artifact paths or links backing the result (run log, outputs, HF revision).
    #[serde(default)]
    pub evidence: Vec<String>,
    /// Optional status note.
    #[serde(default)]
    pub note: String,
}

/// Verified bundle integrity summary.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IntegrityReport {
    /// Files verified against checksums.
    pub files_checked: usize,
    /// Accepted rows across splits.
    pub rows: usize,
    /// Accepted rows per split.
    pub split_counts: BTreeMap<String, usize>,
}

/// Validation report for one objective-scoped release bundle.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidationReport {
    /// Report format version.
    pub schema_version: u32,
    /// Family validated.
    pub family: String,
    /// Objective validated.
    pub objective: Objective,
    /// Release version.
    pub version: String,
    /// Integrity summary.
    pub integrity: IntegrityReport,
    /// QA summary scoped to this objective, when provided.
    pub qa: Option<QaSummary>,
    /// Evaluation report scoped to this objective, when provided.
    pub eval: Option<EvalReport>,
    /// True only when integrity, own QA approval, and own measured eval are all present.
    pub ready: bool,
    /// Evidence still needed before release.
    pub outstanding: Vec<String>,
}

/// Hugging Face account access preflight result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountAccess {
    /// Whether the account check succeeded.
    pub verified: bool,
    /// Verified account name, when available.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// Concrete failure reason, when blocked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
}

/// Publication outcome vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PublicationStatus {
    /// Validation or publishing-account access blocked the release.
    Blocked,
    /// Bundle and account are ready for the actual upload step.
    ReadyForUpload,
}

/// Publication preflight report. Actual upload is an explicit later step.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicationReport {
    /// Report format version.
    pub schema_version: u32,
    /// Publication status.
    pub status: PublicationStatus,
    /// Target Hugging Face repository (`namespace/name`).
    pub hf_repo: String,
    /// Family.
    pub family: String,
    /// Objective.
    pub objective: Objective,
    /// Account access check result.
    pub account: AccountAccess,
    /// Release blockers, empty only when ready for upload.
    pub blockers: Vec<String>,
    /// Validation report backing this preflight.
    pub validation: ValidationReport,
    /// Notion HF Registry entry link, pending until publication.
    pub notion_registry_url: Option<String>,
    /// Note about the upload step.
    pub note: String,
}

/// Validate a bundle independently for one objective and combine its own QA and
/// evaluation report. QA or eval evidence carrying the other objective is
/// rejected, never inherited.
///
/// # Errors
/// Fails on bundle integrity errors or when QA/evaluation evidence or the
/// frozen definition is scoped to a different objective, family, or version.
pub fn validate_bundle(
    bundle_dir: &Path,
    qa: Option<&QaQueue>,
    eval: Option<&EvalReport>,
    definition: Option<&Definition>,
    min_qa_samples: usize,
) -> Result<ValidationReport, Error> {
    let bundle = verify_bundle(bundle_dir)?;
    let release = &bundle.release;
    let mut outstanding = Vec::new();
    if let Some(definition) = definition
        && definition.objective != release.objective
    {
        return Err(invalid(format!(
            "definition_scope_mismatch: definition objective {} does not match bundle objective {}",
            definition.objective.as_str(),
            release.objective.as_str()
        )));
    }
    let qa_summary = if let Some(queue) = qa {
        validate_queue(queue)?;
        if queue.objective != release.objective {
            return Err(invalid(format!(
                "qa_scope_mismatch: QA queue is for {} but bundle is {}",
                queue.objective.as_str(),
                release.objective.as_str()
            )));
        }
        if queue.family != release.family {
            return Err(invalid(format!(
                "qa_scope_mismatch: QA queue is for family {} but bundle is {}",
                queue.family, release.family
            )));
        }
        if let Some(definition) = definition
            && (queue.definition_version != definition.version
                || queue.scorer_version != definition.scorer_version)
        {
            return Err(invalid(
                "qa_definition_mismatch: QA queue version or scorer differs from the frozen definition",
            ));
        }
        if queue.required_sample < min_qa_samples {
            return Err(invalid(format!(
                "qa_sample_requirement: queue requires {} verdicts, release requires at least {min_qa_samples}",
                queue.required_sample
            )));
        }
        for item in &queue.items {
            if !bundle.row_ids.contains(&item.item_id) {
                return Err(invalid(format!(
                    "qa_item_not_in_bundle: {} is not an exported row in this bundle",
                    item.item_id
                )));
            }
        }
        let summary = summarize(queue)?;
        if summary.status != QaStatus::Passed {
            outstanding.push(format!(
                "qa_approval: {} ({} of {} reviewed, {} failed)",
                qa_status_name(summary.status),
                summary.reviewed,
                summary.required_sample,
                summary.failed
            ));
        }
        Some(summary)
    } else {
        outstanding.push("qa_approval: missing own-objective QA queue".to_owned());
        None
    };
    let eval_checked = if let Some(report) = eval {
        if report.schema_version != 1 {
            return Err(invalid("eval_schema_version: unsupported report schema"));
        }
        if report.objective != release.objective {
            return Err(invalid(format!(
                "eval_scope_mismatch: evaluation report is for {} but bundle is {}",
                report.objective.as_str(),
                release.objective.as_str()
            )));
        }
        if report.family != release.family {
            return Err(invalid(format!(
                "eval_scope_mismatch: evaluation report is for family {} but bundle is {}",
                report.family, release.family
            )));
        }
        if let Some(definition) = definition
            && (report.objective != definition.objective
                || report.definition_version != definition.version
                || report.scorer_version != definition.scorer_version
                || report.baseline.model != definition.baseline.model)
        {
            return Err(invalid(
                "eval_definition_mismatch: report objective, definition, scorer, or baseline differs from the frozen definition",
            ));
        }
        match report.status {
            EvalStatus::Pending => {
                outstanding.push(format!(
                    "eval_measurement: pending for {} ({})",
                    report.objective.as_str(),
                    if report.note.trim().is_empty() {
                        "no measured result"
                    } else {
                        report.note.trim()
                    }
                ));
            }
            EvalStatus::Measured => {
                if let Some(definition) = definition
                    && definition.status == DefinitionStatus::PendingInputs
                {
                    return Err(invalid(
                        "eval_inputs_pending: measured result cannot exist for a pending-input definition",
                    ));
                }
                if report.metrics.is_empty() {
                    return Err(invalid("eval_metrics: measured report requires metrics"));
                }
                if report
                    .baseline
                    .revision
                    .as_deref()
                    .unwrap_or("")
                    .trim()
                    .is_empty()
                {
                    return Err(invalid(
                        "eval_baseline_revision: measured report requires the exact baseline revision",
                    ));
                }
                if report.evidence.is_empty() {
                    return Err(invalid(
                        "eval_evidence: measured report requires evidence links",
                    ));
                }
            }
        }
        Some(report.clone())
    } else {
        outstanding.push("eval_measurement: missing own-objective evaluation report".to_owned());
        None
    };
    let ready = outstanding.is_empty()
        && qa_summary
            .as_ref()
            .is_some_and(|summary| summary.status == QaStatus::Passed)
        && eval_checked
            .as_ref()
            .is_some_and(|report| report.status == EvalStatus::Measured);
    Ok(ValidationReport {
        schema_version: 1,
        family: release.family.clone(),
        objective: release.objective,
        version: release.version.clone(),
        integrity: IntegrityReport {
            files_checked: bundle.files_checked,
            rows: bundle.rows,
            split_counts: bundle.split_counts(),
        },
        qa: qa_summary,
        eval: eval_checked,
        ready,
        outstanding,
    })
}

impl VerifiedBundle {
    fn split_counts(&self) -> BTreeMap<String, usize> {
        self.release.split_counts.clone()
    }
}

fn qa_status_name(status: QaStatus) -> &'static str {
    match status {
        QaStatus::Pending => "pending",
        QaStatus::Passed => "passed",
        QaStatus::DefectsFound => "defects_found",
    }
}

/// Run publication preflight: validate the bundle and its own QA/eval, check
/// the target HF repo name, and verify publishing-account access with the
/// `HF_TOKEN` environment variable. Never uploads artifacts.
///
/// # Errors
/// Fails on invalid bundle inputs or when the report cannot be written.
pub fn publish_preflight(
    bundle_dir: &Path,
    qa: Option<&QaQueue>,
    eval: Option<&EvalReport>,
    definition: Option<&Definition>,
    min_qa_samples: usize,
    hf_repo: &str,
    out: &Path,
) -> Result<PublicationReport, Error> {
    let validation = validate_bundle(bundle_dir, qa, eval, definition, min_qa_samples)?;
    let mut blockers = Vec::new();
    if !validation.ready {
        blockers.extend(validation.outstanding.iter().cloned());
    }
    if hf_repo.split('/').count() != 2 || hf_repo.split('/').any(|part| part.is_empty()) {
        blockers.push(format!(
            "hf_repo_invalid: {hf_repo:?} must be namespace/name"
        ));
    }
    let account = if blockers.is_empty() {
        check_account()
    } else {
        // Access is not checked until the release itself has no blockers.
        AccountAccess {
            verified: false,
            user: None,
            failure: None,
        }
    };
    if let Some(failure) = &account.failure {
        blockers.push(failure.clone());
    }
    let status = if blockers.is_empty() {
        PublicationStatus::ReadyForUpload
    } else {
        PublicationStatus::Blocked
    };
    let report = PublicationReport {
        schema_version: 1,
        status,
        hf_repo: hf_repo.to_owned(),
        family: validation.family.clone(),
        objective: validation.objective,
        account,
        blockers,
        validation,
        notion_registry_url: None,
        note: "Preflight only: bundle, QA/eval scope, and account access were checked. The actual upload and Notion HF Registry entry remain explicit follow-up steps.".to_owned(),
    };
    crate::bundle::write_report(out, &report)?;
    Ok(report)
}

fn check_account() -> AccountAccess {
    use std::io::Write as _;
    use std::process::{Command, Stdio};

    let token = std::env::var("HF_TOKEN").unwrap_or_default();
    let token = token.trim();
    if token.is_empty() {
        return AccountAccess {
            verified: false,
            user: None,
            failure: Some("hf_credentials_missing: HF_TOKEN is not set; verify publishing-account access before upload".to_owned()),
        };
    }
    if token
        .chars()
        .any(|c| c.is_control() || c == '"' || c == '\\')
    {
        return AccountAccess {
            verified: false,
            user: None,
            failure: Some(
                "hf_credentials_invalid: HF_TOKEN contains unsupported characters".to_owned(),
            ),
        };
    }
    // Pass the bearer header through stdin curl config, never argv, so it is
    // not visible in /proc/<pid>/cmdline or process listings.
    let spawned = Command::new("curl")
        .args([
            "--silent",
            "--show-error",
            "--fail",
            "--max-time",
            "20",
            "--config",
            "-",
            "https://huggingface.co/api/whoami-v2",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let output = match spawned {
        Ok(mut child) => {
            let header = format!("header = \"Authorization: Bearer {token}\"\n");
            let wrote = child
                .stdin
                .take()
                .map(|mut stdin| stdin.write_all(header.as_bytes()));
            match wrote {
                Some(Ok(())) => child.wait_with_output().map_err(|_| ()),
                Some(Err(_)) | None => {
                    let _ = child.kill();
                    let _ = child.wait();
                    Err(())
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return AccountAccess {
                verified: false,
                user: None,
                failure: Some(
                    "hf_account_access_unverified: curl is not available to verify HF_TOKEN"
                        .to_owned(),
                ),
            };
        }
        Err(_) => Err(()),
    };
    match output {
        Ok(output) if output.status.success() => {
            let value: serde_json::Value =
                serde_json::from_slice(&output.stdout).unwrap_or(serde_json::Value::Null);
            let user = value
                .get("name")
                .and_then(|v| v.as_str())
                .map(str::to_owned);
            match user {
                Some(name) if !name.is_empty() => AccountAccess {
                    verified: true,
                    user: Some(name),
                    failure: None,
                },
                _ => AccountAccess {
                    verified: false,
                    user: None,
                    failure: Some(
                        "hf_account_access_unknown: whoami response did not name an account"
                            .to_owned(),
                    ),
                },
            }
        }
        Ok(_) => AccountAccess {
            verified: false,
            user: None,
            failure: Some(
                "hf_account_access_failed: whoami request was rejected or unreachable".to_owned(),
            ),
        },
        Err(()) => AccountAccess {
            verified: false,
            user: None,
            failure: Some(
                "hf_account_access_unverified: could not run curl to verify HF_TOKEN".to_owned(),
            ),
        },
    }
}

/// Load an evaluation report JSON file.
///
/// # Errors
/// Fails when the file cannot be read or parsed.
pub fn load_eval_report(path: &Path) -> Result<EvalReport, Error> {
    crate::read_json(path)
}
