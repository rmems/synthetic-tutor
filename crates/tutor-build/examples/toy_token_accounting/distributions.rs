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

fn problem_degrees(problems: &str) -> io::Result<BTreeMap<String, u32>> {
    let mut degrees = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for line in problems.lines() {
        let problem: Problem = serde_json::from_str(line)?;
        if !seen.insert(problem.problem_id.clone()) {
            return Err(io::Error::other("duplicate fixture problem ID"));
        }
        if let Parameters::BinomialDerivativeAtPoint { m, .. } = problem.parameters {
            degrees.insert(problem.problem_id, m);
        }
    }
    Ok(degrees)
}

fn candidates() -> io::Result<CandidateSummary> {
    let degrees = problem_degrees(PROBLEMS)?;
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

fn unique_ids<'de, D, T>(deserializer: D) -> Result<BTreeMap<String, T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct IdMap<T>(std::marker::PhantomData<T>);

    impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for IdMap<T> {
        type Value = BTreeMap<String, T>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("an object with unique IDs")
        }

        fn visit_map<M: serde::de::MapAccess<'de>>(
            self,
            mut map: M,
        ) -> Result<Self::Value, M::Error> {
            let mut items = BTreeMap::new();
            while let Some(id) = map.next_key::<String>()? {
                if items.contains_key(&id) {
                    return Err(serde::de::Error::custom(format!(
                        "duplicate lineage or member ID {id:?}"
                    )));
                }
                items.insert(id, map.next_value()?);
            }
            Ok(items)
        }
    }

    deserializer.deserialize_map(IdMap(std::marker::PhantomData))
}

#[derive(Deserialize)]
struct Reference {
    unique_retained_problems: usize,
    reused_train_lineages: usize,
    #[serde(deserialize_with = "unique_ids")]
    lineages: BTreeMap<String, Lineage>,
}

#[derive(Deserialize)]
struct Lineage {
    decision: Decision,
    #[serde(deserialize_with = "unique_ids")]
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
            "{:<20} {:<10} {:<11} {:<6} {:<15} Unavailable rows",
            "Tokenizer", "Revision", "Objective", "Rows", "Known targets"
        )?;
        for group in &self.token_accounting.profiles {
            for (objective, data) in &group.objectives {
                let targets = data.known_totals.map_or_else(
                    || "unavailable".to_owned(),
                    |counts| counts.loss_bearing.to_string(),
                );
                writeln!(
                    out,
                    "{:<20} {:<10} {:<11} {:<6} {:<15} {}",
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
    fn mixed_problem_kinds_require_unique_ids_in_both_orders() {
        let binomial = PROBLEMS.lines().next().unwrap();
        let mut polynomial: Problem = serde_json::from_str(binomial).unwrap();
        let original_id = polynomial.problem_id.clone();
        polynomial.parameters = Parameters::PolynomialDerivativeAtPoint {
            coefficients: vec![0, 1, 0, 2],
            point: 1,
        };
        let duplicate = serde_json::to_string(&polynomial).unwrap();
        polynomial.problem_id = "polynomial_derivative_at_point/v1/seed-3".into();
        let unique = serde_json::to_string(&polynomial).unwrap();

        for input in [
            format!("{unique}\n{binomial}"),
            format!("{binomial}\n{unique}"),
        ] {
            assert_eq!(
                problem_degrees(&input).unwrap(),
                BTreeMap::from([(original_id.clone(), 3)])
            );
        }
        for input in [
            format!("{duplicate}\n{binomial}"),
            format!("{binomial}\n{duplicate}"),
            format!("{duplicate}\n{duplicate}"),
        ] {
            assert_eq!(
                problem_degrees(&input).unwrap_err().to_string(),
                "duplicate fixture problem ID"
            );
        }
    }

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
    fn repeated_member_key_cannot_replace_an_objective() {
        let input = r#"{
            "decision":{"status":"retain","split":"train"},
            "members":{"row":{"objective":"sft"},"row":{"objective":"cpt"}}
        }"#;
        assert!(serde_json::from_str::<Lineage>(input).is_err());
    }

    #[test]
    fn token_columns_align_with_their_headings() {
        let groups = serde_json::from_str(super::super::FIXTURE).unwrap();
        let report = FixtureReport::new(super::super::report_fixture(groups).unwrap()).unwrap();
        let mut output = Vec::new();
        report.table(&mut output).unwrap();
        let table = String::from_utf8(output).unwrap();
        let mut lines = table.lines();
        let header = lines.next().unwrap();
        let first = lines.next().unwrap();
        for (label, value) in [
            ("Rows", "2"),
            ("Known targets", "11"),
            ("Unavailable rows", "0"),
        ] {
            assert_eq!(header.find(label).unwrap(), first.find(value).unwrap());
        }
    }

    #[test]
    fn inconsistent_reference_counts_are_rejected() {
        let mut input: Reference = serde_json::from_str(LINEAGES).unwrap();
        input.unique_retained_problems += 1;
        assert!(lineage_summary(input).is_err());
    }
}
