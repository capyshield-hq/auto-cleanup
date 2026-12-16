mod clean;
mod display;
mod history;
mod policy;
mod prompt;
mod scan;
mod schedule;
mod setup;
mod status;
mod update;

use anyhow::Result;
use capyclean::config::Config;
use clap::{Args, CommandFactory, Parser, Subcommand};
use std::io::IsTerminal;

#[derive(Debug, Parser)]
#[command(
    name = "capyclean",
    version,
    about = "Local-first developer cleanup policies"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<CommandKind>,
}

#[derive(Debug, Subcommand)]
enum CommandKind {
    Setup,
    Scan {
        #[arg(long)]
        json: bool,
        #[arg(long)]
        policy: Option<String>,
    },
    Clean {
        #[arg(long)]
        policy: String,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        yes: bool,
    },
    #[command(alias = "show")]
    Status {
        #[arg(long)]
        json: bool,
    },
    Schedule {
        #[command(subcommand)]
        action: ScheduleAction,
    },
    History,
    Update,
}

#[derive(Debug, Subcommand)]
enum ScheduleAction {
    Show,
    Set(ScheduleSetArgs),
    Pause(ConfirmArgs),
    Resume(ConfirmArgs),
    Remove(ConfirmArgs),
}

#[derive(Debug, Args)]
struct ScheduleSetArgs {
    #[arg(long)]
    daily: bool,
    #[arg(long, default_value = "03:00")]
    at: String,
    #[arg(long, value_parser = ["launchd", "systemd", "cron"])]
    backend: Option<String>,
    #[arg(long)]
    yes: bool,
}

#[derive(Debug, Args)]
struct ConfirmArgs {
    #[arg(long)]
    yes: bool,
}

pub(super) fn run() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        None => {
            if !Config::path()?.exists() && std::io::stdin().is_terminal() {
                setup::run()
            } else {
                Cli::command().print_help()?;
                println!();
                Ok(())
            }
        }
        Some(CommandKind::Setup) => setup::run(),
        Some(CommandKind::Scan { json, policy }) => scan::run(json, policy.as_deref()),
        Some(CommandKind::Clean {
            policy,
            dry_run,
            yes,
        }) => clean::run(&policy, dry_run, yes),
        Some(CommandKind::Status { json }) => status::run(json),
        Some(CommandKind::Schedule { action }) => schedule::run(action),
        Some(CommandKind::History) => history::run(),
        Some(CommandKind::Update) => update::run(),
    }
}
