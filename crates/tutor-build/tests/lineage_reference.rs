//! Offline reference contract for #55. The fixture never enters the assembler.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use tutor_build::dedup::normalize;
use tutor_build::splits::{Split, hash_split};

const INPUT: &str = include_str!("fixtures/lineage_reference/input.json");
const EXPECTED: &str = include_str!("fixtures/lineage_reference/expected.json");

#[derive(Deserialize)]
struct Fixture {
    train_reuse_roots: BTreeSet<String>,
    rows: Vec<Row>,
}

#[derive(Deserialize)]
struct Row {
    id: String,
    parent: Option<String>,
    objective: Objective,
    expression: String,
    frozen_split: Option<Split>,
    #[serde(default)]
    held_out: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Objective {
    Cpt,
    Sft,
}

#[derive(Serialize)]
struct Report<'a> {
    unique_retained_problems: usize,
    reused_train_lineages: usize,
    lineages: BTreeMap<&'a str, Lineage<'a>>,
}

#[derive(Serialize)]
struct Lineage<'a> {
    decision: Decision,
    members: BTreeMap<&'a str, Member<'a>>,
}

#[derive(PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Decision {
    HeldOut,
    FrozenConflict,
    UnapprovedReuse,
    Retain { split: Split },
    TrainOnlyReuse { split: Split },
}

#[derive(Serialize)]
struct Member<'a> {
    objective: Objective,
    expression: &'a str,
    frozen_split: Option<Split>,
}

fn root_of<'a>(row: &'a Row, rows: &BTreeMap<&str, &'a Row>) -> &'a str {
    let mut cursor = row;
    let mut visited = BTreeSet::new();
    while let Some(parent) = &cursor.parent {
        assert!(
            visited.insert(cursor.id.as_str()),
            "cycle in reference data"
        );
        cursor = rows.get(parent.as_str()).expect("parent in reference data");
    }
    &cursor.id
}

fn decision(root: &str, rows: &[&Row], train_reuse: bool) -> Decision {
    if rows.iter().any(|row| row.held_out) {
        return Decision::HeldOut;
    }
    let frozen: BTreeSet<_> = rows.iter().filter_map(|row| row.frozen_split).collect();
    if frozen.len() > 1 {
        return Decision::FrozenConflict;
    }
    let split = frozen.first().copied().unwrap_or_else(|| hash_split(root));
    let objectives: BTreeSet<_> = rows.iter().map(|row| row.objective).collect();
    if objectives.len() == 1 {
        return Decision::Retain { split };
    }
    if train_reuse && split == Split::Train {
        return Decision::TrainOnlyReuse { split };
    }
    Decision::UnapprovedReuse
}

fn report(fixture: &Fixture) -> Report<'_> {
    let rows: BTreeMap<_, _> = fixture
        .rows
        .iter()
        .map(|row| (row.id.as_str(), row))
        .collect();
    assert_eq!(rows.len(), fixture.rows.len(), "unique fixture row IDs");
    let mut groups: BTreeMap<&str, Vec<&Row>> = BTreeMap::new();
    for row in rows.values() {
        groups.entry(root_of(row, &rows)).or_default().push(row);
    }
    let lineages: BTreeMap<_, _> = groups
        .into_iter()
        .map(|(root, rows)| {
            let decision = decision(root, &rows, fixture.train_reuse_roots.contains(root));
            let members = rows
                .into_iter()
                .map(|row| {
                    (
                        row.id.as_str(),
                        Member {
                            objective: row.objective,
                            expression: &row.expression,
                            frozen_split: row.frozen_split,
                        },
                    )
                })
                .collect();
            (root, Lineage { decision, members })
        })
        .collect();
    let reused_train_lineages = lineages
        .values()
        .filter(|entry| matches!(entry.decision, Decision::TrainOnlyReuse { .. }))
        .count();
    let retained_single = lineages
        .values()
        .filter(|entry| matches!(entry.decision, Decision::Retain { .. }))
        .count();
    Report {
        unique_retained_problems: retained_single + reused_train_lineages,
        reused_train_lineages,
        lineages,
    }
}

#[test]
fn cross_objective_reference_matches_expected_with_either_input_order() {
    let mut fixture: Fixture = serde_json::from_str(INPUT).unwrap();
    let expected: serde_json::Value = serde_json::from_str(EXPECTED).unwrap();
    let first = serde_json::to_vec(&report(&fixture)).unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&first).unwrap(),
        expected
    );

    fixture.rows.reverse();
    assert_eq!(serde_json::to_vec(&report(&fixture)).unwrap(), first);
}

#[test]
fn a_sign_change_remains_distinct_and_sft_only_retains_its_frozen_split() {
    let mut fixture: Fixture = serde_json::from_str(INPUT).unwrap();
    let positive = &fixture
        .rows
        .iter()
        .find(|row| row.id == "reuse-document")
        .unwrap()
        .expression;
    let negative = &fixture
        .rows
        .iter()
        .find(|row| row.id == "negative-dialogue")
        .unwrap()
        .expression;
    assert_ne!(normalize(positive), normalize(negative));

    fixture.rows.retain(|row| row.id == "negative-dialogue");
    let report = report(&fixture);
    assert_eq!(report.unique_retained_problems, 1);
    assert_eq!(report.reused_train_lineages, 0);
    assert!(matches!(
        report.lineages["negative-dialogue"].decision,
        Decision::Retain {
            split: Split::Validation
        }
    ));
}

#[test]
fn a_reuse_marker_never_overrides_a_non_train_frozen_split() {
    let mut fixture: Fixture = serde_json::from_str(INPUT).unwrap();
    fixture
        .rows
        .iter_mut()
        .find(|row| row.id == "reuse-document")
        .unwrap()
        .frozen_split = Some(Split::Validation);
    let report = report(&fixture);
    assert_eq!(report.reused_train_lineages, 0);
    assert!(matches!(
        report.lineages["reuse-document"].decision,
        Decision::UnapprovedReuse
    ));
    assert_eq!(
        report.lineages["reuse-document"].members["reuse-document"].frozen_split,
        Some(Split::Validation)
    );
}

#[test]
fn unapproved_train_pair_stays_excluded() {
    let mut fixture: Fixture = serde_json::from_str(INPUT).unwrap();
    assert!(fixture.train_reuse_roots.remove("reuse-document"));
    let report = report(&fixture);
    let lineage = &report.lineages["reuse-document"];
    assert!(matches!(lineage.decision, Decision::UnapprovedReuse));
    assert_eq!(
        lineage.members["reuse-document"].frozen_split,
        Some(Split::Train)
    );
    assert_eq!(report.reused_train_lineages, 0);
    assert_eq!(report.unique_retained_problems, 2);
}
