//! `tutor-eval` — frozen evaluation checks, human QA queue, per-objective
//! bundle validation, and Hugging Face publication preflight.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use tutor_eval::bundle::build_bundle;
use tutor_eval::definition::{
    Objective, load_definition, validate_definition, validate_definition_set,
};
use tutor_eval::qa::{Verdict, init_queue, load_queue, record_verdict, summarize};
use tutor_eval::report::{EvalReport, load_eval_report, publish_preflight, validate_bundle};
use tutor_eval::{CardMetadata, Error};

/// Frozen per-objective evaluation, QA, and export tooling.
#[derive(Parser)]
#[command(name = "tutor-eval", version, about)]
struct Cli {
    /// What to do.
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Validate frozen evaluation definitions and reject cross-objective leakage.
    FreezeCheck {
        /// Directory of definition JSON files.
        #[arg(long, default_value = "evals/definitions")]
        definitions: PathBuf,
        /// Repository root used to resolve frozen held-out source paths.
        #[arg(long, default_value = ".")]
        root: PathBuf,
    },
    /// Build or summarize the human QA queue.
    Qa {
        /// QA action.
        #[command(subcommand)]
        action: QaCommand,
    },
    /// Stage an immutable per-objective Hugging Face export bundle.
    Bundle {
        /// `tutor-build` output directory.
        #[arg(long)]
        source: PathBuf,
        /// Dataset family name.
        #[arg(long)]
        family: String,
        /// Objective: sft or cpt.
        #[arg(long)]
        objective: ObjectiveArg,
        /// Release version, matching the assembly manifest.
        #[arg(long)]
        version: String,
        /// Card metadata JSON (coverage, provenance, permitted_uses, verification, limits).
        #[arg(long)]
        card: PathBuf,
        /// New output directory; existing paths are refused.
        #[arg(long)]
        out: PathBuf,
    },
    /// Validate one objective-scoped bundle and produce its independent report.
    Validate {
        /// Bundle directory.
        #[arg(long)]
        bundle: PathBuf,
        /// QA queue JSON for this objective and family.
        #[arg(long)]
        qa: Option<PathBuf>,
        /// Evaluation report JSON for this objective and family.
        #[arg(long)]
        eval_report: Option<PathBuf>,
        /// Frozen evaluation definition JSON.
        #[arg(long)]
        definition: Option<PathBuf>,
        /// Minimum required QA verdicts.
        #[arg(long, default_value_t = 30)]
        min_qa_samples: usize,
        /// Write the validation report here.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Exit 2 when the release is not ready.
        #[arg(long)]
        require_ready: bool,
    },
    /// Preflight publishing-account access before a Hugging Face upload.
    Publish {
        /// Bundle directory.
        #[arg(long)]
        bundle: PathBuf,
        /// QA queue JSON for this objective and family.
        #[arg(long)]
        qa: PathBuf,
        /// Evaluation report JSON for this objective and family.
        #[arg(long)]
        eval_report: PathBuf,
        /// Frozen evaluation definition JSON.
        #[arg(long)]
        definition: PathBuf,
        /// Minimum required QA verdicts.
        #[arg(long, default_value_t = 30)]
        min_qa_samples: usize,
        /// Target Hugging Face repository (`namespace/name`).
        #[arg(long)]
        hf_repo: String,
        /// Write the publication report here.
        #[arg(long)]
        out: PathBuf,
    },
}

#[derive(Subcommand)]
enum QaCommand {
    /// Sample rows deterministically into a new QA queue.
    Init {
        /// Frozen evaluation definition JSON.
        #[arg(long)]
        definition: PathBuf,
        /// Dataset family name.
        #[arg(long)]
        family: String,
        /// Export JSONL row files to sample from.
        #[arg(long, required = true, num_args = 1..)]
        rows: Vec<PathBuf>,
        /// Number of sampled items (pilot requirement: at least 30).
        #[arg(long, default_value_t = 30)]
        sample: usize,
        /// Deterministic sampling seed.
        #[arg(long, default_value_t = 0)]
        seed: u64,
        /// Queue output JSON.
        #[arg(long)]
        out: PathBuf,
    },
    /// Record one reviewer verdict in a queue.
    Record {
        /// Queue JSON (updated in place).
        #[arg(long)]
        queue: PathBuf,
        /// Sampled item ID (`row_id`).
        #[arg(long)]
        item: String,
        /// Reviewer or independent review run identifier.
        #[arg(long)]
        reviewer: String,
        /// Overall verdict.
        #[arg(long, value_enum)]
        result: ResultArg,
        /// Criterion result as `name=true` or `name=false` (repeat for each criterion).
        #[arg(long = "check", required = true)]
        checks: Vec<String>,
        /// Defect reason code for a failing item (repeatable).
        #[arg(long = "defect")]
        defects: Vec<String>,
        /// Optional reviewer notes.
        #[arg(long, default_value = "")]
        notes: String,
    },
    /// Print aggregated QA counts and rates.
    Summary {
        /// Queue JSON.
        #[arg(long)]
        queue: PathBuf,
    },
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum ObjectiveArg {
    Sft,
    Cpt,
}

impl From<ObjectiveArg> for Objective {
    fn from(value: ObjectiveArg) -> Self {
        match value {
            ObjectiveArg::Sft => Self::Sft,
            ObjectiveArg::Cpt => Self::Cpt,
        }
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum ResultArg {
    Pass,
    Fail,
}

fn print_json<T: serde::Serialize>(value: &T) -> Result<(), Error> {
    println!(
        "{}",
        serde_json::to_string_pretty(value).map_err(|source| Error::Json {
            path: PathBuf::from("<stdout>"),
            source,
        })?
    );
    Ok(())
}

fn read_card(path: &Path) -> Result<CardMetadata, Error> {
    serde_json::from_slice(&std::fs::read(path).map_err(|source| Error::Io {
        path: path.to_owned(),
        source,
    })?)
    .map_err(|source| Error::Json {
        path: path.to_owned(),
        source,
    })
}

fn load_definition_files(dir: &Path, root: &Path) -> Result<Vec<tutor_eval::Definition>, Error> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|source| Error::Io {
            path: dir.to_owned(),
            source,
        })?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    paths.sort();
    if paths.is_empty() {
        return Err(tutor_eval::Error::Invalid(format!(
            "definition_set: no definition JSON files in {}",
            dir.display()
        )));
    }
    let mut definitions = Vec::new();
    for path in &paths {
        let definition = load_definition(path)?;
        validate_definition(&definition, root)?;
        definitions.push(definition);
    }
    validate_definition_set(&definitions)?;
    Ok(definitions)
}

fn load_eval(path: Option<&Path>) -> Result<Option<EvalReport>, Error> {
    path.map(load_eval_report).transpose()
}

fn run() -> Result<ExitCode, Error> {
    match Cli::parse().command {
        Command::FreezeCheck { definitions, root } => {
            let loaded = load_definition_files(&definitions, &root)?;
            print_json(&serde_json::json!({
                "valid": true,
                "definitions": loaded.iter().map(|d| serde_json::json!({
                    "objective": d.objective,
                    "version": d.version,
                    "status": d.status,
                    "scorer_version": d.scorer_version,
                    "tasks": d.sources.iter().map(|s| s.tasks.len()).sum::<usize>(),
                })).collect::<Vec<_>>(),
            }))?;
        }
        Command::Qa { action } => match action {
            QaCommand::Init {
                definition,
                family,
                rows,
                sample,
                seed,
                out,
            } => {
                let definition = load_definition(&definition)?;
                let queue = init_queue(&definition, &family, &rows, sample, seed)?;
                tutor_eval::write_json(&out, &queue)?;
                print_json(&serde_json::json!({
                    "out": out,
                    "objective": queue.objective,
                    "family": queue.family,
                    "sampled": queue.items.len(),
                    "required_sample": queue.required_sample,
                }))?;
            }
            QaCommand::Record {
                queue,
                item,
                reviewer,
                result,
                checks,
                defects,
                notes,
            } => {
                let mut parsed = load_queue(&queue)?;
                let mut check_map = BTreeMap::new();
                for check in &checks {
                    let (name, value) = check.split_once('=').ok_or_else(|| {
                        Error::Invalid(format!("qa_check: {check:?} must be name=true|false"))
                    })?;
                    let boolean = match value {
                        "true" => true,
                        "false" => false,
                        _ => {
                            return Err(Error::Invalid(format!(
                                "qa_check: {name} value must be true or false"
                            )));
                        }
                    };
                    if check_map.insert(name.to_owned(), boolean).is_some() {
                        return Err(Error::Invalid(format!(
                            "qa_check: duplicate criterion {name}"
                        )));
                    }
                }
                record_verdict(
                    &mut parsed,
                    &item,
                    tutor_eval::QaVerdict {
                        reviewer,
                        result: match result {
                            ResultArg::Pass => Verdict::Pass,
                            ResultArg::Fail => Verdict::Fail,
                        },
                        checks: check_map,
                        defects,
                        notes,
                    },
                )?;
                tutor_eval::write_json(&queue, &parsed)?;
                print_json(&summarize(&parsed)?)?;
            }
            QaCommand::Summary { queue } => {
                let parsed = load_queue(&queue)?;
                print_json(&summarize(&parsed)?)?;
            }
        },
        Command::Bundle {
            source,
            family,
            objective,
            version,
            card,
            out,
        } => {
            let card = read_card(&card)?;
            let release = build_bundle(&source, &family, objective.into(), &version, &card, &out)?;
            print_json(&serde_json::json!({
                "out": out,
                "family": release.family,
                "objective": release.objective,
                "version": release.version,
                "split_counts": release.split_counts,
                "files": release.files.keys().collect::<Vec<_>>(),
            }))?;
        }
        Command::Validate {
            bundle,
            qa,
            eval_report,
            definition,
            min_qa_samples,
            out,
            require_ready,
        } => {
            let queue = qa.as_deref().map(load_queue).transpose()?;
            let eval = load_eval(eval_report.as_deref())?;
            let def = definition.as_deref().map(load_definition).transpose()?;
            let report = validate_bundle(
                &bundle,
                queue.as_ref(),
                eval.as_ref(),
                def.as_ref(),
                min_qa_samples,
            )?;
            if let Some(path) = out {
                tutor_eval::write_json(&path, &report)?;
            }
            print_json(&report)?;
            if require_ready && !report.ready {
                return Ok(ExitCode::from(2));
            }
        }
        Command::Publish {
            bundle,
            qa,
            eval_report,
            definition,
            min_qa_samples,
            hf_repo,
            out,
        } => {
            let queue = load_queue(&qa)?;
            let eval = load_eval_report(&eval_report)?;
            let def = load_definition(&definition)?;
            let report = publish_preflight(
                &bundle,
                Some(&queue),
                Some(&eval),
                Some(&def),
                min_qa_samples,
                &hf_repo,
                &out,
            )?;
            print_json(&report)?;
            if report.status == tutor_eval::report::PublicationStatus::Blocked {
                return Ok(ExitCode::from(2));
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("tutor-eval: {error}");
            ExitCode::FAILURE
        }
    }
}
