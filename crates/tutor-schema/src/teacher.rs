//! Exact teacher selection and row-level evidence.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A displayed model in the direct Hyperagent roster. JSON uses the exact label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum HyperagentModel {
    /// DeepSeek V4.1 Flash 1214.
    #[serde(rename = "DeepSeek V4.1 Flash 1214")]
    DeepseekV41Flash1214,
    /// DeepSeek V4.1 Flash.
    #[serde(rename = "DeepSeek V4.1 Flash")]
    DeepseekV41Flash,
    /// DeepSeek V4 Pro.
    #[serde(rename = "DeepSeek V4 Pro")]
    DeepseekV4Pro,
    /// DeepSeek V4 Flash.
    #[serde(rename = "DeepSeek V4 Flash")]
    DeepseekV4Flash,
    /// Kimi K3.1 Pro.
    #[serde(rename = "Kimi K3.1 Pro")]
    KimiK31Pro,
    /// Kimi K3.
    #[serde(rename = "Kimi K3")]
    KimiK3,
    /// Kimi K2.6.
    #[serde(rename = "Kimi K2.6")]
    KimiK26,
    /// Mistral Large 4.
    #[serde(rename = "Mistral Large 4")]
    MistralLarge4,
}

/// Teacher metadata carried with the dialogue through assembly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "channel", rename_all = "snake_case", deny_unknown_fields)]
pub enum TeacherProvenance {
    /// Direct Hyperagent selection. All entries currently have pending rights.
    Hyperagent {
        /// Exact displayed model label.
        model: HyperagentModel,
        /// Operator-recorded thread identifier, when available.
        thread_id: Option<String>,
        /// Operator-recorded run identifier, when available.
        run_id: Option<String>,
        /// Operator-recorded serving provider, when evidenced.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        serving_provider: Option<String>,
        /// Operator-recorded served revision, when evidenced.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        served_revision: Option<String>,
        /// Operator-recorded timestamp.
        recorded_at: String,
        /// SHA-256 of the original task pack bytes.
        task_pack_sha256: String,
        /// SHA-256 of the original returned artifact bytes.
        artifact_sha256: String,
        /// SHA-256 of the original import manifest bytes.
        manifest_sha256: String,
        /// Repository evidence references and unresolved approval requirements.
        rights_evidence: Vec<String>,
    },
}
