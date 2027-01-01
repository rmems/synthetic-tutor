//! The curriculum topic vocabulary used to check lesson topics and
//! prerequisites against `curriculum/registry-v1.json`.

use std::sync::OnceLock;

use serde::Deserialize;
use tutor_schema::InstructionalDocument;

const REGISTRY_JSON: &str = include_str!("../../../curriculum/registry-v1.json");

#[derive(Deserialize)]
struct Registry {
    topics: Vec<Topic>,
}

#[derive(Deserialize)]
struct Topic {
    id: String,
    prerequisites: Vec<String>,
}

fn registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        serde_json::from_str(REGISTRY_JSON).expect("curriculum/registry-v1.json is valid JSON")
    })
}

/// The registered prerequisites of `topic`, or `None` when it is unknown.
pub fn prerequisites(topic: &str) -> Option<Vec<String>> {
    registry()
        .topics
        .iter()
        .find(|entry| entry.id == topic)
        .map(|entry| entry.prerequisites.clone())
}

/// Whether `topic` exists in the curriculum registry.
pub fn has_topic(topic: &str) -> bool {
    registry().topics.iter().any(|entry| entry.id == topic)
}

/// Check that a document's topic exists and its prerequisites match the
/// registry exactly, in registry order.
pub fn validate_document_topics(document: &InstructionalDocument) -> Result<(), String> {
    let Some(expected) = prerequisites(&document.topic) else {
        return Err(format!(
            "topic {:?} is not in curriculum/registry-v1.json",
            document.topic
        ));
    };
    for prerequisite in &document.prerequisites {
        if !has_topic(prerequisite) {
            return Err(format!(
                "prerequisite {prerequisite:?} is not in curriculum/registry-v1.json"
            ));
        }
    }
    if document.prerequisites != expected {
        return Err(format!(
            "prerequisites for {:?} are {:?}, expected registry prerequisites {:?}",
            document.topic, document.prerequisites, expected
        ));
    }
    Ok(())
}
