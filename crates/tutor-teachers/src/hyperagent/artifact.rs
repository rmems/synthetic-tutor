//! Returned wording and manifest validation.

use serde::Deserialize;
use tutor_schema::HyperagentModel;

use super::pack::{Channel, TaskPack, validate_dialogue};
use crate::Error;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReturnedArtifact {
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
pub(super) struct Manifest {
    version: u32,
    channel: Channel,
    model: HyperagentModel,
    task_pack_sha256: String,
    artifact_sha256: String,
    pub(super) recorded_at: String,
    pub(super) thread_id: Option<String>,
    pub(super) run_id: Option<String>,
    pub(super) serving_provider: Option<String>,
    pub(super) served_revision: Option<String>,
}

pub(super) type Selection<'a> = (u32, Channel, HyperagentModel, &'a str);

impl Manifest {
    pub(super) fn validate(
        &self,
        expected: Selection<'_>,
        artifact_hash: &str,
    ) -> Result<(), Error> {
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

impl ReturnedArtifact {
    pub(super) fn validate(&self, expected: Selection<'_>) -> Result<(), Error> {
        if (
            self.version,
            self.channel,
            self.model,
            self.task_pack_sha256.as_str(),
        ) != expected
        {
            return Err(
                "returned artifact must match the task pack version, channel, model and hash"
                    .into(),
            );
        }
        Ok(())
    }
}

pub(super) fn apply_replacements(
    pack: &mut TaskPack,
    artifact: ReturnedArtifact,
) -> Result<(), Error> {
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
