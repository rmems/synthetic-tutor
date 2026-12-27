//! Offline task-pack import and quarantine for direct Hyperagent.

use std::path::Path;

use serde_json::{Value, json};
use tutor_schema::{HyperagentModel, NamedVersion, TeacherProvenance};

use self::artifact::{Manifest, ReturnedArtifact, apply_replacements};
use self::pack::TaskPack;
use crate::handoff::{read, write_new};
use crate::{Error, sha256};

mod artifact;
mod pack;
mod pilot_admission;

pub use pilot_admission::{PilotAdmission, check_pilot_admission};

pub use pack::{BaselinePaths, export_task_pack};

const VERSION: u32 = 1;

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
    returned.validate(selection)?;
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
mod tests;
