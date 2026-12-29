//! Offline token-accounting example driven by invented span lengths.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};

#[path = "toy_token_accounting/distributions.rs"]
mod distributions;

#[derive(clap::Parser)]
#[command(about = "Summarize the bundled offline toy fixtures")]
struct Options {
    #[arg(long, value_enum, default_value = "accounting")]
    format: Format,
}

#[derive(clap::ValueEnum, Clone, Copy)]
enum Format {
    Accounting,
    Distributions,
    Table,
}

const FIXTURE: &str = include_str!("fixtures/toy_token_accounting.json");

#[derive(Deserialize, Serialize)]
struct Profile {
    tokenizer: String,
    revision: String,
    template: String,
    special_tokens: Vec<String>,
    max_length: NonZeroU32,
    truncation: Truncation,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Truncation {
    KeepPrefix,
}

#[derive(Clone, Copy, Deserialize, Serialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "snake_case")]
enum Objective {
    Cpt,
    Sft,
}

#[derive(Deserialize)]
struct FixtureGroup {
    profile: Profile,
    cases: FixtureCases,
}

#[derive(Default)]
struct FixtureCases {
    cpt: Option<Vec<Case>>,
    sft: Option<Vec<Case>>,
}

impl<'de> Deserialize<'de> for FixtureCases {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct CasesVisitor;

        impl<'de> serde::de::Visitor<'de> for CasesVisitor {
            type Value = FixtureCases;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("an object of objective case lists")
            }

            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                mut map: M,
            ) -> Result<Self::Value, M::Error> {
                let mut cases = FixtureCases::default();
                while let Some(objective) = map.next_key::<Objective>()? {
                    let (slot, name) = match objective {
                        Objective::Cpt => (&mut cases.cpt, "cpt"),
                        Objective::Sft => (&mut cases.sft, "sft"),
                    };
                    if slot.is_some() {
                        return Err(serde::de::Error::duplicate_field(name));
                    }
                    *slot = Some(map.next_value()?);
                }
                Ok(cases)
            }
        }

        deserializer.deserialize_map(CasesVisitor)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    id: String,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    spans: Option<Vec<Span>>,
}

#[derive(Deserialize)]
struct Span {
    role: Role,
    tokens: u32,
}

#[derive(Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Role {
    Template,
    Document,
    Student,
    Tutor,
}

impl Objective {
    fn is_target(self, role: Role) -> io::Result<bool> {
        match (self, role) {
            (_, Role::Template) | (Self::Sft, Role::Student) => Ok(false),
            (Self::Cpt, Role::Document) | (Self::Sft, Role::Tutor) => Ok(true),
            _ => Err(io::Error::other("span role is invalid for the objective")),
        }
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize)]
struct Counts {
    raw: u64,
    rendered: u64,
    retained: u64,
    truncated: u64,
    masked: u64,
    loss_bearing: u64,
    padding: u64,
}

impl Counts {
    fn add(&mut self, row: Self) {
        self.raw += row.raw;
        self.rendered += row.rendered;
        self.retained += row.retained;
        self.truncated += row.truncated;
        self.masked += row.masked;
        self.loss_bearing += row.loss_bearing;
        self.padding += row.padding;
    }
}

#[derive(Serialize)]
struct RowReport {
    id: String,
    counts: Option<Counts>,
}

#[derive(Serialize)]
struct ObjectiveReport {
    rows: Vec<RowReport>,
    unavailable_rows: usize,
    known_totals: Option<Counts>,
}

#[derive(Serialize)]
struct ProfileReport {
    profile: Profile,
    objectives: BTreeMap<Objective, ObjectiveReport>,
}

#[derive(Serialize)]
struct Report {
    schema_version: u32,
    count_source: &'static str,
    unique_cases: usize,
    profiles: Vec<ProfileReport>,
}

fn count_spans(objective: Objective, spans: &[Span], profile: &Profile) -> io::Result<Counts> {
    let mut counts = Counts::default();
    let mut remaining = u64::from(profile.max_length.get());
    for span in spans {
        let target = objective.is_target(span.role)?;
        let tokens = u64::from(span.tokens);
        let retained = match profile.truncation {
            Truncation::KeepPrefix => tokens.min(remaining),
        };
        remaining -= retained;
        counts.rendered += tokens;
        if span.role != Role::Template {
            counts.raw += tokens;
        }
        if target {
            counts.loss_bearing += retained;
        }
    }
    counts.padding = remaining;
    counts.retained = u64::from(profile.max_length.get()) - remaining;
    counts.truncated = counts.rendered - counts.retained;
    counts.masked = counts.retained - counts.loss_bearing;
    Ok(counts)
}

fn report_objective(
    objective: Objective,
    cases: Vec<Case>,
    profile: &Profile,
) -> io::Result<ObjectiveReport> {
    let mut report = ObjectiveReport {
        rows: Vec::new(),
        unavailable_rows: 0,
        known_totals: None,
    };
    let mut seen_cases = BTreeSet::new();
    for Case { id, spans } in cases {
        if !seen_cases.insert(id.clone()) {
            return Err(io::Error::other(format!(
                "duplicate case {id:?} in one objective"
            )));
        }
        let counts = spans
            .as_deref()
            .map(|spans| count_spans(objective, spans, profile))
            .transpose()?;
        if let Some(counts) = counts {
            report.known_totals.get_or_insert_default().add(counts);
        } else {
            report.unavailable_rows += 1;
        }
        report.rows.push(RowReport { id, counts });
    }
    Ok(report)
}

fn report_fixture(fixture: Vec<FixtureGroup>) -> io::Result<Report> {
    let mut report = Report {
        schema_version: 1,
        count_source: "invented_hand_counts",
        unique_cases: 0,
        profiles: Vec::new(),
    };
    let mut seen_tokenizers = BTreeSet::new();
    for FixtureGroup { profile, cases } in fixture {
        if !seen_tokenizers.insert((profile.tokenizer.clone(), profile.revision.clone())) {
            return Err(io::Error::other(
                "duplicate tokenizer revision in toy fixture",
            ));
        }
        let objectives = [(Objective::Cpt, cases.cpt), (Objective::Sft, cases.sft)]
            .into_iter()
            .filter_map(|(objective, cases)| cases.map(|cases| (objective, cases)))
            .map(|(objective, cases)| {
                let report = report_objective(objective, cases, &profile)?;
                Ok((objective, report))
            })
            .collect::<io::Result<_>>()?;
        report.profiles.push(ProfileReport {
            profile,
            objectives,
        });
    }
    report.unique_cases = report
        .profiles
        .iter()
        .flat_map(|profile| profile.objectives.values())
        .flat_map(|objective| objective.rows.iter().map(|row| row.id.as_str()))
        .collect::<BTreeSet<_>>()
        .len();
    Ok(report)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let report = report_fixture(serde_json::from_str(FIXTURE)?)?;
    let mut stdout = io::stdout().lock();
    use clap::Parser;
    match Options::parse().format {
        Format::Accounting => serde_json::to_writer_pretty(&mut stdout, &report)?,
        Format::Distributions => {
            serde_json::to_writer_pretty(&mut stdout, &distributions::FixtureReport::new(report)?)?
        }
        Format::Table => return Ok(distributions::FixtureReport::new(report)?.table(&mut stdout)?),
    }
    use std::io::Write as _;
    writeln!(stdout)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hand_counts_reconcile_by_profile_and_objective() {
        let report = report_fixture(serde_json::from_str(FIXTURE).unwrap()).unwrap();
        assert_eq!(report.unique_cases, 5);
        let a = &report.profiles[0].objectives;
        let b = &report.profiles[1].objectives;
        assert_eq!(
            a[&Objective::Cpt].known_totals,
            Some(Counts {
                raw: 13,
                rendered: 17,
                retained: 14,
                truncated: 3,
                masked: 3,
                loss_bearing: 11,
                padding: 2,
            })
        );
        let sft = &a[&Objective::Sft];
        assert_eq!(a[&Objective::Cpt].rows[0].id, sft.rows[0].id);
        assert_eq!(
            sft.known_totals,
            Some(Counts {
                raw: 20,
                rendered: 25,
                retained: 21,
                truncated: 4,
                masked: 16,
                loss_bearing: 5,
                padding: 3,
            })
        );
        assert_eq!(sft.unavailable_rows, 1);
        assert_eq!(sft.rows[3].counts, None);
        let empty_target = sft.rows[1].counts.unwrap();
        assert_eq!(empty_target.loss_bearing, 0);
        assert_eq!(empty_target.masked, 8);
        assert_eq!(empty_target.truncated, 3);
        assert!(!b.contains_key(&Objective::Cpt));
        assert_eq!(
            b[&Objective::Sft].known_totals,
            Some(Counts {
                raw: 5,
                rendered: 6,
                retained: 6,
                truncated: 0,
                masked: 3,
                loss_bearing: 3,
                padding: 0,
            })
        );
    }

    #[test]
    fn unavailable_only_counts_are_not_reported_as_zero() {
        let mut groups: Vec<FixtureGroup> = serde_json::from_str(FIXTURE).unwrap();
        groups[0]
            .cases
            .sft
            .as_mut()
            .unwrap()
            .retain(|case| case.spans.is_none());
        let report = report_fixture(groups).unwrap();
        let sft = &report.profiles[0].objectives[&Objective::Sft];
        assert_eq!(sft.unavailable_rows, 1);
        assert_eq!(sft.known_totals, None);
    }

    #[test]
    fn malformed_lists_and_missing_spans_are_rejected() {
        for input in [r#"{"sft":null}"#, "[[],[]]"] {
            assert!(
                serde_json::from_str::<FixtureCases>(input).is_err(),
                "{input}"
            );
        }
        for input in [r#"{"id":"case"}"#, r#"{"id":"case","span":null}"#] {
            assert!(serde_json::from_str::<Case>(input).is_err(), "{input}");
        }
        assert!(
            serde_json::from_str::<Case>(r#"{"id":"case","spans":null}"#)
                .unwrap()
                .spans
                .is_none()
        );
    }

    #[test]
    fn repeated_objective_keys_are_rejected() {
        let error = serde_json::from_str::<FixtureCases>(r#"{"sft":[],"sft":[]}"#)
            .err()
            .expect("duplicate objective key");
        assert!(error.to_string().contains("duplicate field"));
    }

    #[test]
    fn duplicate_cases_and_invalid_objective_roles_are_rejected() {
        let mut groups: Vec<FixtureGroup> = serde_json::from_str(FIXTURE).unwrap();
        let cases = groups[0].cases.sft.as_mut().unwrap();
        cases[1].id = cases[0].id.clone();
        assert!(report_fixture(groups).is_err());

        let mut groups: Vec<FixtureGroup> = serde_json::from_str(FIXTURE).unwrap();
        let cases = groups[0].cases.sft.as_mut().unwrap();
        cases[0].spans.as_mut().unwrap()[0].role = Role::Document;
        assert!(report_fixture(groups).is_err());
    }
}
