//! Hermes-friendly local command. No live provider execution is implemented.
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use tutor_teachers::{
    BaselinePaths, Error, PilotAdmission, TeacherConfig, check_pilot_admission, export_task_pack,
    import_task_pack, mock_smoke, prepare_request, replay_response, synthetic_response,
};

#[derive(Parser)]
#[command(
    version,
    about = "Offline teacher readiness; never calls a live provider"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Export an unsent direct-Hyperagent wording task pack.
    ExportTaskPack {
        #[arg(long)]
        model: String,
        #[arg(long)]
        problem: PathBuf,
        #[arg(long)]
        attempt_spec: PathBuf,
        #[arg(long)]
        dialogue: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Validate original direct-Hyperagent files and quarantine the candidate.
    ImportTaskPack {
        #[arg(long)]
        task_pack: PathBuf,
        #[arg(long)]
        artifact: PathBuf,
        #[arg(long)]
        manifest: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Hold typed held-out overlap or unverified rows in an offline task-pack check.
    CheckPilotAdmission {
        #[arg(long)]
        task_pack: PathBuf,
        #[arg(long)]
        heldout_problems: PathBuf,
    },
    /// Emit an unsent, versioned fixture request for a later Hermes-owned call.
    PrepareRequest {
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        out: PathBuf,
    },
    /// Emit a synthetic response without contacting the configured teacher.
    MockResponse {
        #[arg(long)]
        request: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Verify and validate a saved response; exit 2 means admission remains blocked.
    ReplayResponse {
        #[arg(long)]
        request: PathBuf,
        #[arg(long)]
        response: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Generate and validate two mock math candidates; never training data.
    MockSmoke {
        /// Optional non-secret JSON configuration; defaults to built-in mock.
        #[arg(long)]
        config: Option<PathBuf>,
        /// New output directory; its parent must exist. Existing paths are refused.
        #[arg(long)]
        out: PathBuf,
    },
    /// Validate future provider settings locally; this does not authorize calls.
    CheckConfig {
        #[arg(long)]
        config: PathBuf,
    },
}

fn read_config(path: &std::path::Path) -> Result<TeacherConfig, Error> {
    TeacherConfig::from_json(&std::fs::read_to_string(path)?)
}

fn read_optional_config(path: Option<PathBuf>) -> Result<TeacherConfig, Error> {
    Ok(path
        .as_deref()
        .map(read_config)
        .transpose()?
        .unwrap_or_default())
}

fn print_report(report: &serde_json::Value) -> Result<(), Error> {
    println!("{}", serde_json::to_string_pretty(report)?);
    Ok(())
}

fn run_pilot_admission(task_pack: &Path, heldout_problems: &Path) -> Result<ExitCode, Error> {
    let result = check_pilot_admission(task_pack, heldout_problems)?;
    print_report(&serde_json::json!({"result": result, "admitted": false}))?;
    Ok(match result {
        PilotAdmission::NoTypedOverlap => ExitCode::SUCCESS,
        PilotAdmission::HeldOutOverlap | PilotAdmission::Unverified => ExitCode::from(2),
    })
}

fn run() -> Result<ExitCode, Error> {
    match Cli::parse().command {
        Command::ExportTaskPack {
            model,
            problem,
            attempt_spec,
            dialogue,
            out,
        } => {
            let model = serde_json::from_value(serde_json::Value::String(model))
                .map_err(|_| "select one exact Hyperagent model label from docs/rights.md")?;
            export_task_pack(
                model,
                BaselinePaths {
                    problem: &problem,
                    attempt_spec: &attempt_spec,
                    dialogue: &dialogue,
                },
                &out,
            )?;
        }
        Command::ImportTaskPack {
            task_pack,
            artifact,
            manifest,
            out,
        } => {
            let report = import_task_pack(&task_pack, &artifact, &manifest, &out)?;
            print_report(&report)?;
            return Ok(ExitCode::from(2));
        }
        Command::CheckPilotAdmission {
            task_pack,
            heldout_problems,
        } => return run_pilot_admission(&task_pack, &heldout_problems),
        Command::PrepareRequest { config, out } => {
            let config = read_optional_config(config)?;
            prepare_request(&config, &out)?;
            println!(
                "Unsent request prepared. Provider contact requires rights evidence and explicit approval."
            );
        }
        Command::MockResponse { request, out } => synthetic_response(&request, &out)?,
        Command::ReplayResponse {
            request,
            response,
            out,
        } => {
            print_report(&replay_response(&request, &response, &out)?)?;
            return Ok(ExitCode::from(2));
        }
        Command::MockSmoke { config, out } => {
            let config = read_optional_config(config)?;
            print_report(&mock_smoke(&config, &out)?)?;
        }
        Command::CheckConfig { config } => {
            read_config(&config)?;
            println!(
                "Configuration valid (offline mock or pinned DeepSeek through OpenRouter). No endpoint contacted or credential read. Live generation, training and export remain BLOCKED pending RM-2500 exact model/route/vendor evidence, approved generation spec and explicit run approval. Hermes file handoff is available; actual provider routing remains unverified."
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("tutor-teachers: {error}");
            ExitCode::FAILURE
        }
    }
}
