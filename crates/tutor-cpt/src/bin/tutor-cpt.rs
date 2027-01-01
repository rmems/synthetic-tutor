//! `tutor-cpt` — build a verified continued-pretraining document release.
//!
//! ```sh
//! tutor-cpt build --family derivative-power-rule-cpt --release v1 \
//!   --problems out/verified/problems.jsonl \
//!   --out datasets/cpt-derivative-power-rule
//! ```

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use tutor_cpt::{BuildConfig, BuildReport, build};

/// Build verified instructional-document releases for continued pretraining.
#[derive(Parser)]
#[command(name = "tutor-cpt", version, about)]
struct Cli {
    /// What to do.
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Generate/validate, verify, deduplicate, decontaminate, split, and
    /// export a CPT document family release.
    Build {
        /// Dataset family name; used as the default output folder name.
        #[arg(long)]
        family: String,
        /// Release identifier recorded in the manifest (e.g. v1).
        #[arg(long)]
        release: String,
        /// Verified problems JSONL grounding the documents.
        #[arg(long)]
        problems: PathBuf,
        /// Supplied document files (.json or .jsonl). Omit to generate one
        /// procedural document per verified problem.
        #[arg(long, num_args = 1.., value_name = "DOCUMENTS.json[l]")]
        documents: Vec<PathBuf>,
        /// Held-out eval directory for decontamination (input only).
        #[arg(long, default_value = "evals/heldout")]
        heldout: PathBuf,
        /// Output directory (default `datasets/cpt-<family>/`, gitignored).
        #[arg(long)]
        out: Option<PathBuf>,
        /// Previous CPT manifest; its document/problem split assignments stay
        /// frozen.
        #[arg(long)]
        previous_manifest: Option<PathBuf>,
        /// SFT release manifest read read-only to align problem splits and
        /// record train-only lineage reuse.
        #[arg(long)]
        sft_manifest: Option<PathBuf>,
        /// Maximum documents copied into `qa-sample.json`.
        #[arg(long, default_value_t = 5)]
        qa_sample_size: usize,
    },
}

fn main() -> ExitCode {
    let Cli {
        command:
            Command::Build {
                family,
                release,
                problems,
                documents,
                heldout,
                out,
                previous_manifest,
                sft_manifest,
                qa_sample_size,
            },
    } = Cli::parse();
    if let Err(reason) = valid_family(&family) {
        eprintln!("invalid --family {family:?}: {reason}");
        return ExitCode::FAILURE;
    }
    let out_dir = out.unwrap_or_else(|| PathBuf::from("datasets").join(format!("cpt-{family}")));
    let config = BuildConfig {
        family,
        release,
        problems,
        documents,
        heldout_dir: heldout,
        out_dir,
        previous_manifest,
        sft_manifest,
        qa_sample_size,
    };
    match build(&config) {
        Ok(report) => {
            print_report(&report);
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("tutor-cpt: {error}");
            ExitCode::FAILURE
        }
    }
}

fn valid_family(family: &str) -> Result<(), String> {
    let mut chars = family.chars();
    let Some(first) = chars.next() else {
        return Err("must not be empty".to_owned());
    };
    if !first.is_ascii_lowercase() && !first.is_ascii_digit() {
        return Err("must start with [a-z0-9]".to_owned());
    }
    if !chars.all(valid_family_char) {
        return Err("only [a-z0-9_-] characters are allowed".to_owned());
    }
    Ok(())
}

fn valid_family_char(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_'
}

fn print_report(report: &BuildReport) {
    println!(
        "{}: {} accepted, {} rejected ({} candidates)",
        report.out_dir.display(),
        report.accepted,
        report.rejected,
        report.candidates
    );
    for (split, count) in &report.split_counts {
        println!("  {split}: {count}");
    }
    for (code, count) in &report.rejected_by_reason {
        println!("  rejected {code}: {count}");
    }
    if report.accepted == 0 {
        eprintln!("warning: no documents survived the pipeline; split files are empty");
    }
    println!("manifest: {}", report.manifest_path.display());
    println!("manifest sha256: {}", report.manifest_sha256);
}
