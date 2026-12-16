use super::{
    policy::planned_operations,
    prompt::{confirm, require_terminal},
    ConfirmArgs, ScheduleAction,
};
use anyhow::{anyhow, Context, Result};
use capyclean::{
    catalog,
    config::{valid_time, Config, Schedule},
    scheduler,
};
use std::process::Command;

pub(super) fn run(action: ScheduleAction) -> Result<()> {
    match action {
        ScheduleAction::Show => {
            let config = Config::load().context("run `capyclean setup` first")?;
            match config.schedule {
                Some(schedule) => println!(
                    "{} at {} ({}, {})",
                    if schedule.enabled {
                        "enabled"
                    } else {
                        "paused"
                    },
                    schedule.at,
                    schedule.backend,
                    if scheduler::is_active(&schedule) {
                        "registered"
                    } else {
                        "not registered"
                    }
                ),
                None => println!("No schedule is configured."),
            }
            Ok(())
        }
        ScheduleAction::Set(options) => {
            if !options.daily {
                return Err(anyhow!("schedule set requires --daily"));
            }
            let mut config =
                Config::load().context("run `capyclean setup` and approve categories first")?;
            if config.policy.categories.is_empty() {
                return Err(anyhow!(
                    "approve cleanup categories with `capyclean setup` before scheduling"
                ));
            }
            if !valid_time(&options.at) {
                return Err(anyhow!("--at must be a valid 24-hour time such as 03:00"));
            }
            let backend = options
                .backend
                .unwrap_or_else(|| preferred_scheduler().unwrap_or_default());
            if backend.is_empty() {
                return Err(anyhow!(
                    "no supported native scheduler detected; choose --backend cron explicitly"
                ));
            }
            if !options.yes {
                require_terminal()?;
                println!(
                    "Will schedule policy daily: {}",
                    config.policy.categories.join(", ")
                );
                if !config.policy.project_roots.is_empty() {
                    println!("Project roots:");
                    for root in &config.policy.project_roots {
                        println!("  {}", root.display());
                    }
                }
                println!("Planned operations:");
                for operation in planned_operations(&config.policy) {
                    println!("  {}: {}", operation.category, operation.operation);
                }
                if !confirm(&format!(
                    "Install the {backend} job for {} local time?",
                    options.at
                ))? {
                    println!("Schedule setup cancelled.");
                    return Ok(());
                }
            }
            scheduler::install(&backend, &options.at)?;
            config.schedule = Some(Schedule {
                backend: backend.clone(),
                at: options.at.clone(),
                enabled: true,
            });
            config.save()?;
            println!(
                "Daily schedule installed using {backend} at {} local time.",
                options.at
            );
            Ok(())
        }
        ScheduleAction::Pause(options) => change_schedule(options, "pause"),
        ScheduleAction::Resume(options) => change_schedule(options, "resume"),
        ScheduleAction::Remove(options) => change_schedule(options, "remove"),
    }
}

fn change_schedule(options: ConfirmArgs, operation: &str) -> Result<()> {
    let mut config = Config::load().context("run `capyclean setup` first")?;
    let schedule = config
        .schedule
        .clone()
        .ok_or_else(|| anyhow!("no schedule is configured"))?;
    if !options.yes {
        require_terminal()?;
        if !confirm(&format!("{operation} the {} schedule?", schedule.backend))? {
            println!("No changes made.");
            return Ok(());
        }
    }
    match operation {
        "pause" => {
            scheduler::pause(&schedule)?;
            config.schedule.as_mut().expect("schedule exists").enabled = false;
        }
        "resume" => {
            scheduler::install(&schedule.backend, &schedule.at)?;
            config.schedule.as_mut().expect("schedule exists").enabled = true;
        }
        "remove" => {
            scheduler::remove(&schedule)?;
            config.schedule = None;
        }
        _ => unreachable!(),
    }
    config.save()?;
    println!("Schedule {operation}d.");
    Ok(())
}

pub(super) fn preferred_scheduler() -> Option<String> {
    match std::env::consts::OS {
        "macos" if catalog::find_executable("launchctl").is_some() => Some("launchd".into()),
        "linux" => {
            let systemctl = catalog::find_executable("systemctl")?;
            Command::new(systemctl)
                .args(["--user", "show-environment"])
                .output()
                .ok()
                .filter(|output| output.status.success())
                .map(|_| "systemd".into())
        }
        _ => None,
    }
}
