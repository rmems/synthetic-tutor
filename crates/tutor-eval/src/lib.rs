//! Evaluation definitions, human QA queue, and per-objective export
//! validation/publication for issue
//! [#21](https://github.com/rmems/synthetic-tutor/issues/21).
//!
//! CPT and SFT are tracked as separate objectives. Each objective freezes its
//! own held-out task IDs, source hashes, scorer version, decoding and
//! thresholds in `evals/definitions/`. QA records and measured eval reports
//! carry their objective and family, and validation rejects a bundle whose QA
//! approval or measured result belongs to the other objective.

pub mod bundle;
pub mod definition;
pub mod qa;
pub mod report;

use std::path::{Path, PathBuf};

pub use bundle::{CardMetadata, ReleaseInfo, build_bundle};
pub use definition::{
    Baseline, Decoding, Definition, DefinitionStatus, Objective, Source, Task, load_definition,
    validate_definition, validate_definition_set,
};
pub use qa::{
    QaItem, QaQueue, QaStatus, QaSummary, QaVerdict, Verdict, init_queue, record_verdict, summarize,
};
pub use report::{
    EvalReport, EvalStatus, PublicationReport, ValidationReport, publish_preflight, validate_bundle,
};

/// Errors from reading, validating, staging, or publishing evaluation artifacts.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Invalid input or failed invariant, with a stable reason code prefix.
    #[error("{0}")]
    Invalid(String),
    /// Underlying file I/O error.
    #[error("io {path}: {source}")]
    Io {
        /// Path that failed.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },
    /// JSON parse or serialization error.
    #[error("json {path}: {source}")]
    Json {
        /// Path that failed to parse or serialize.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: serde_json::Error,
    },
}

pub(crate) fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}

pub(crate) fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, Error> {
    let bytes = std::fs::read(path).map_err(|source| Error::Io {
        path: path.to_owned(),
        source,
    })?;
    serde_json::from_slice(&bytes).map_err(|source| Error::Json {
        path: path.to_owned(),
        source,
    })
}

/// Write a value as pretty JSON atomically to `path`.
///
/// # Errors
/// Fails when serialization or the atomic write fails.
pub fn write_json<T: serde::Serialize>(path: &Path, value: &T) -> Result<(), Error> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|source| Error::Json {
        path: path.to_owned(),
        source,
    })?;
    write_atomic(path, &bytes)
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).map_err(|source| Error::Io {
        path: parent.to_owned(),
        source,
    })?;
    atomicwrites::AtomicFile::new_with_tmpdir(path, atomicwrites::AllowOverwrite, parent)
        .write(|file| {
            use std::io::Write as _;
            file.write_all(bytes)
        })
        .map_err(|error| invalid(format!("cannot write {}: {error:?}", path.display())))
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

pub(crate) fn sha256_file(path: &Path) -> Result<(String, u64), Error> {
    let bytes = std::fs::read(path).map_err(|source| Error::Io {
        path: path.to_owned(),
        source,
    })?;
    Ok((sha256_hex(&bytes), bytes.len() as u64))
}
