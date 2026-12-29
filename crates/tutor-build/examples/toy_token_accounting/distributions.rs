//! Descriptive summaries of the bundled fixtures. Each has its own ID namespace.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};

use serde::{Deserialize, Serialize};
use tutor_schema::{Parameters, Problem};

use super::{Objective, Report};

const ROWS: &str = include_str!("../../tests/fixtures/rows/valid.jsonl");
const PROBLEMS: &str = include_str!("../../tests/fixtures/problems/problems.jsonl");
const LINEAGES: &str = include_str!("../../tests/fixtures/lineage_reference/expected.json");

#[derive(Serialize)]
pub(super) struct FixtureReport {
    schema_version: u32,
    token_accounting: Report,
    sft_candidates: CandidateSummary,
    lineage_reference: LineageSummary,
}

#[derive(Deserialize)]
struct Candidate {
    problem_id: String,
    topic: String,
    row_type: String,
}

// Rows include duplicates and an intentionally invalid dialogue. Describe
// candidates before admission without asking the assembler to export them.
#[derive(Serialize)]
struct CandidateSummary {
    tokenizer_counts: &'static str,
    difficulty_rubric: &'static str,
    rows: usize,
    unique_problems: usize,
    by_problem: BTreeMap<String, usize>,
    by_difficulty: BTreeMap<String, usize>,
    by_topic: BTreeMap<String, usize>,
    by_attempt: BTreeMap<String, usize>,
}

fn problem_degrees() -> io::Result<BTreeMap<String, u32>> {
    let mut degrees = BTreeMap::new();
    for line in PROBLEMS.lines() {
        let problem: Problem = serde_json::from_str(line)?;
        if let Parameters::BinomialDerivativeAtPoint { m, .. } = problem.parameters
            && degrees.insert(problem.problem_id, m).is_some()
        {
            return Err(io::Error::other("duplicate fixture problem ID"));
        }
    }
    Ok(degrees)
}

fn candidates() -> io::Result<CandidateSummary> {
    let degrees = problem_degrees()?;
    let mut by_problem = BTreeMap::new();
    let mut by_difficulty = BTreeMap::new();
    let mut by_topic = BTreeMap::new();
    let mut by_attempt = BTreeMap::new();
    for line in ROWS.lines() {
        let row: Candidate = serde_json::from_str(line)?;
        let difficulty = degrees
            .get(&row.problem_id)
            .map_or_else(|| "unknown".to_owned(), |degree| format!("degree_{degree}"));
        *by_problem.entry(row.problem_id).or_default() += 1;
        *by_difficulty.entry(difficulty).or_default() += 1;
        *by_topic.entry(row.topic).or_default() += 1;
        *by_attempt.entry(row.row_type).or_default() += 1;
    }
    Ok(CandidateSummary {
        tokenizer_counts: "unavailable",
        difficulty_rubric: "binomial_degree_v1",
        rows: ROWS.lines().count(),
        unique_problems: by_problem.len(),
        by_problem,
        by_difficulty,
        by_topic,
        by_attempt,
    })
}

#[derive(Deserialize)]
struct Reference {
    unique_retained_problems: usize,
    reused_train_lineages: usize,
    lineages: BTreeMap<String, Lineage>,
}

#[derive(Deserialize)]
struct Lineage {
    decision: Decision,
    members: BTreeMap<String, Member>,
}

#[derive(Deserialize)]
struct Member {
    objective: Objective,
}

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Decision {
    HeldOut,
    FrozenConflict,
    UnapprovedReuse,
    Retain { split: tutor_build::splits::Split },
    TrainOnlyReuse { split: tutor_build::splits::Split },
}

#[derive(Default, Serialize)]
struct LineageSummary {
    tokenizer_counts: &'static str,
    rows: usize,
    unique_lineages: usize,
    unique_retained_problems: usize,
    reused_train_lineages: usize,
    members_per_lineage: BTreeMap<String, usize>,
    retained_rows: BTreeMap<Objective, BTreeMap<String, usize>>,
    excluded_rows: BTreeMap<String, usize>,
}

impl LineageSummary {
    fn tally(&mut self, root: String, lineage: Lineage) -> io::Result<()> {
        use tutor_build::splits::Split;
        let count = lineage.members.len();
        self.rows += count;
        self.members_per_lineage.insert(root, count);
        let split = match lineage.decision {
            Decision::Retain { split } => Ok(split),
            Decision::TrainOnlyReuse {
                split: Split::Train,
            } => {
                self.reused_train_lineages += 1;
                Ok(Split::Train)
            }
            Decision::TrainOnlyReuse { .. } => return Err(io::Error::other("non-train reuse")),
            Decision::HeldOut => Err("held_out"),
            Decision::FrozenConflict => Err("frozen_conflict"),
            Decision::UnapprovedReuse => Err("unapproved_reuse"),
        };
        match split {
            Ok(split) => {
                self.unique_retained_problems += 1;
                for member in lineage.members.values() {
                    let splits = self.retained_rows.entry(member.objective).or_default();
                    *splits.entry(split.as_str().into()).or_default() += 1;
                }
            }
            Err(reason) => *self.excluded_rows.entry(reason.into()).or_default() += count,
        }
        Ok(())
    }
}

fn lineage_summary(reference: Reference) -> io::Result<LineageSummary> {
    let mut summary = LineageSummary {
        tokenizer_counts: "unavailable",
        unique_lineages: reference.lineages.len(),
        ..Default::default()
    };
    let mut seen = BTreeSet::new();
    for (root, lineage) in reference.lineages {
        if lineage.members.is_empty() || lineage.members.keys().any(|id| !seen.insert(id.clone())) {
            return Err(io::Error::other("empty lineage or repeated member ID"));
        }
        summary.tally(root, lineage)?;
    }
    if summary.unique_retained_problems != reference.unique_retained_problems
        || summary.reused_train_lineages != reference.reused_train_lineages
    {
        return Err(io::Error::other("lineage reference totals disagree"));
    }
    Ok(summary)
}

impl FixtureReport {
    pub(super) fn new(token_accounting: Report) -> io::Result<Self> {
        Ok(Self {
            schema_version: 1,
            token_accounting,
            sft_candidates: candidates()?,
            lineage_reference: lineage_summary(serde_json::from_str(LINEAGES)?)?,
        })
    }

    pub(super) fn table(&self, out: &mut impl Write) -> io::Result<()> {
        writeln!(
            out,
            "Tokenizer\tRevision\tObjective\tRows\tKnown targets\tUnavailable rows"
        )?;
        for group in &self.token_accounting.profiles {
            for (objective, data) in &group.objectives {
                let targets = data.known_totals.map_or_else(
                    || "unavailable".to_owned(),
                    |counts| counts.loss_bearing.to_string(),
                );
                writeln!(
                    out,
                    "{}\t{}\t{}\t{}\t{}\t{}",
                    group.profile.tokenizer,
                    group.profile.revision,
                    match objective {
                        Objective::Cpt => "cpt",
                        Objective::Sft => "sft",
                    },
                    data.rows.len(),
                    targets,
                    data.unavailable_rows
                )?;
            }
        }
        let candidates = &self.sft_candidates;
        writeln!(
            out,
            "\nSFT candidates\t{} rows\t{} problems\ttokens unavailable",
            candidates.rows, candidates.unique_problems
        )?;
        for (tag, count) in &candidates.by_difficulty {
            writeln!(out, "{tag}\t{count}")?;
        }
        let lineage = &self.lineage_reference;
        writeln!(
            out,
            "\nLineage reference\t{} rows\t{} roots\ttokens unavailable",
            lineage.rows, lineage.unique_lineages
        )?;
        writeln!(
            out,
            "Retained roots\t{}\nTrain reuse roots\t{}",
            lineage.unique_retained_problems, lineage.reused_train_lineages
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidate_distributions_include_unknown_and_repeated_problems() {
        let report = candidates().unwrap();
        assert_eq!((report.rows, report.unique_problems), (7, 4));
        assert_eq!(report.by_difficulty["unknown"], 1);
        assert_eq!(report.by_difficulty["degree_4"], 3);
        for counts in [
            &report.by_problem,
            &report.by_topic,
            &report.by_difficulty,
            &report.by_attempt,
        ] {
            assert_eq!(counts.values().sum::<usize>(), report.rows);
        }
    }

    #[test]
    fn shared_train_pair_counts_once_and_all_members_reconcile() {
        let report = lineage_summary(serde_json::from_str(LINEAGES).unwrap()).unwrap();
        assert_eq!((report.rows, report.unique_lineages), (9, 5));
        assert_eq!(
            (
                report.unique_retained_problems,
                report.reused_train_lineages
            ),
            (3, 1)
        );
        assert_eq!(report.retained_rows[&Objective::Cpt]["train"], 1);
        assert_eq!(report.retained_rows[&Objective::Sft]["train"], 1);
        assert_eq!(report.retained_rows[&Objective::Sft]["validation"], 2);
        assert_eq!(report.excluded_rows["held_out"], 3);
        assert_eq!(report.excluded_rows["frozen_conflict"], 2);
        let retained = report
            .retained_rows
            .values()
            .flat_map(|splits| splits.values())
            .sum::<usize>();
        assert_eq!(
            retained + report.excluded_rows.values().sum::<usize>(),
            report.rows
        );
    }

    #[test]
    fn inconsistent_reference_counts_are_rejected() {
        let mut input: Reference = serde_json::from_str(LINEAGES).unwrap();
        input.unique_retained_problems += 1;
        assert!(lineage_summary(input).is_err());
    }
}
