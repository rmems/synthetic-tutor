//! Offline checks for the seeded curriculum vocabulary.

use std::collections::BTreeSet;
use std::path::Path;

use serde::Deserialize;

const FIXTURE: &str = include_str!("../../../curriculum/registry-v1.json");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Registry {
    schema_version: u32,
    tracks: Vec<String>,
    topics: Vec<Topic>,
    implementations: Vec<Implementation>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Topic {
    id: String,
    aliases: Vec<String>,
    track: String,
    prerequisites: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Implementation {
    id: String,
    topic: String,
    language: String,
    framework: Option<String>,
    version: Option<String>,
    runtime: Option<String>,
    verifier: String,
    objective: Objective,
    status: Status,
    evidence: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Objective {
    Cpt,
    Sft,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Status {
    Existing,
    Planned,
}

impl Implementation {
    fn compatible(&self) -> bool {
        matches!(
            (
                self.language.as_str(),
                self.framework.as_deref(),
                self.runtime.as_deref()
            ),
            ("math", None, None)
                | ("python", Some("numpy" | "pytorch"), Some("cpython"))
                | ("sql", None, Some("sqlite"))
        )
    }

    // This tests the registry's status distinction. It is not a release gate.
    fn has_existing_evidence(&self) -> bool {
        self.status == Status::Existing && self.evidence.is_some()
    }
}

fn validate(registry: &Registry) -> Result<(), &'static str> {
    let tracks: BTreeSet<_> = registry.tracks.iter().collect();
    if registry.schema_version != 1 || tracks.len() != registry.tracks.len() {
        return Err("invalid version or repeated track");
    }
    if tracks.iter().any(|id| !stable_id(id)) {
        return Err("invalid stable id");
    }
    validate_names(registry)?;
    let topics: BTreeSet<_> = registry.topics.iter().map(|topic| &topic.id).collect();
    if registry.topics.iter().any(|topic| {
        !tracks.contains(&topic.track) || topic.prerequisites.iter().any(|id| !topics.contains(id))
    }) {
        return Err("unknown track or prerequisite");
    }
    validate_prerequisites(&registry.topics)?;
    validate_implementations(&registry.implementations, &topics)
}

fn validate_names(registry: &Registry) -> Result<(), &'static str> {
    let names = registry
        .topics
        .iter()
        .flat_map(|topic| std::iter::once(&topic.id).chain(topic.aliases.iter()))
        .chain(registry.implementations.iter().map(|entry| &entry.id));
    let mut seen = BTreeSet::new();
    for name in names {
        if !stable_id(name) {
            return Err("invalid stable id");
        }
        if !seen.insert(name) {
            return Err("duplicate id or ambiguous alias");
        }
    }
    Ok(())
}

fn validate_implementations(
    entries: &[Implementation],
    topics: &BTreeSet<&String>,
) -> Result<(), &'static str> {
    if entries
        .iter()
        .any(|entry| !topics.contains(&entry.topic) || !entry.compatible())
    {
        return Err("unknown topic or incompatible implementation");
    }
    if entries
        .iter()
        .any(|entry| entry.status == Status::Existing && !entry.has_existing_evidence())
    {
        return Err("existing implementation requires evidence");
    }
    Ok(())
}

fn stable_id(id: &str) -> bool {
    id.split('.').all(|part| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
    })
}

fn validate_prerequisites(topics: &[Topic]) -> Result<(), &'static str> {
    let mut resolved = BTreeSet::new();
    while resolved.len() < topics.len() {
        let previous = resolved.len();
        for topic in topics {
            if topic.prerequisites.iter().all(|id| resolved.contains(id)) {
                resolved.insert(&topic.id);
            }
        }
        if previous == resolved.len() {
            return Err("cyclic prerequisites");
        }
    }
    Ok(())
}

fn fixture() -> Registry {
    serde_json::from_str(FIXTURE).unwrap()
}

#[test]
fn registry_links_current_math_evidence_and_keeps_runtime_examples_planned() {
    let registry = fixture();
    assert_eq!(validate(&registry), Ok(()));
    let [math, numpy, pytorch, sql] = registry.implementations.as_slice() else {
        panic!("expected the four seed implementations");
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let evidence = "docs/derivative-pilot-readiness.md";
    assert_eq!(math.evidence.as_deref(), Some(evidence));
    assert!(root.join(evidence).is_file());
    assert!(math.has_existing_evidence());
    assert_eq!(math.id, "math.product_rule");
    assert_eq!(math.topic, "calculus.derivatives.product_rule");
    assert_eq!(math.verifier, "rust.step_replay");
    assert!(matches!(math.objective, Objective::Sft));
    assert!(math.runtime.is_none());
    assert_eq!(
        (numpy.id.as_str(), numpy.topic.as_str()),
        ("numpy.tensor_shapes", "ml.tensor_shapes")
    );
    assert_eq!(
        (pytorch.id.as_str(), pytorch.topic.as_str()),
        ("pytorch.tensor_shapes", "ml.tensor_shapes")
    );
    assert_eq!(
        (sql.id.as_str(), sql.topic.as_str()),
        ("sqlite.joins", "data.sql.joins")
    );
    assert_eq!(numpy.framework.as_deref(), Some("numpy"));
    assert_eq!(pytorch.framework.as_deref(), Some("pytorch"));
    assert_eq!(math.language, "math");
    assert_eq!(math.framework, None);
    for python in [numpy, pytorch] {
        assert_eq!(python.language, "python");
        assert_eq!(python.runtime.as_deref(), Some("cpython"));
    }
    assert_eq!(sql.language, "sql");
    assert_eq!(sql.runtime.as_deref(), Some("sqlite"));
    assert_eq!(sql.framework, None);
    for entry in [numpy, pytorch, sql] {
        assert!(!entry.has_existing_evidence());
        assert!(entry.version.is_none());
        assert!(entry.evidence.is_none());
        assert!(entry.verifier.starts_with("planned."));
    }
}

#[test]
fn registry_rejects_bad_references_and_pairings() {
    let mut registry = fixture();
    registry.topics[1]
        .prerequisites
        .push("missing.topic".into());
    assert_eq!(validate(&registry), Err("unknown track or prerequisite"));

    let mut registry = fixture();
    registry.topics[0].prerequisites = vec![registry.topics[0].id.clone()];
    assert_eq!(validate(&registry), Err("cyclic prerequisites"));

    let mut registry = fixture();
    registry.implementations[1].language = "sql".into();
    assert_eq!(
        validate(&registry),
        Err("unknown topic or incompatible implementation")
    );
}

#[test]
fn registry_rejects_duplicate_ids_and_aliases_shadowing_ids() {
    let mut registry = fixture();
    registry.implementations[1].id = registry.implementations[0].id.clone();
    assert_eq!(validate(&registry), Err("duplicate id or ambiguous alias"));

    let mut registry = fixture();
    let shadowed = registry.topics[0].id.clone();
    registry.topics[1].aliases.push(shadowed);
    assert_eq!(validate(&registry), Err("duplicate id or ambiguous alias"));
}

#[test]
fn registry_math_prerequisites_match_coverage_matrix() {
    let matrix = include_str!("../../../curriculum/coverage-matrix.md");
    for topic in fixture().topics {
        let prefix = format!("| `{}`", topic.id);
        let row = matrix.lines().find(|line| line.starts_with(&prefix));
        if topic.track == "v1.mathematics" {
            let prerequisites = row
                .unwrap()
                .split('|')
                .nth(3)
                .unwrap()
                .split('`')
                .skip(1)
                .step_by(2)
                .collect::<Vec<_>>();
            assert_eq!(topic.prerequisites, prerequisites, "{}", topic.id);
        } else {
            assert!(
                row.is_none(),
                "planning topic {} has a coverage row",
                topic.id
            );
        }
    }
}

#[test]
fn registry_preserves_the_published_track_order() {
    // The v1 math track precedes the five v2 tracks in the #35 roadmap.
    assert_eq!(
        fixture().tracks,
        [
            "v1.mathematics",
            "v2.ai_ml_data",
            "v2.software_engineering",
            "v2.systems_gpu",
            "v2.scientific_computing",
            "v2.platform_extensions",
        ]
    );
}
