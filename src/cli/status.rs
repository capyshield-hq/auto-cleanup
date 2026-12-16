use super::{display::print_preview, policy::planned_operations};
use anyhow::{Context, Result};
use capyclean::{catalog, cleanup, config::Config, scheduler};

pub(super) fn run(json_output: bool) -> Result<()> {
    let config = match Config::load() {
        Ok(config) => config,
        Err(error) if !Config::path()?.exists() => {
            if json_output {
                println!(
                    "{}",
                    serde_json::json!({"configured": false, "reason": "run capyclean setup"})
                );
            } else {
                println!("CapyClean is not configured. Run `capyclean setup`.");
            }
            let _ = error;
            return Ok(());
        }
        Err(error) => return Err(error).context("load current cleanup setup"),
    };
    let categories = catalog::discover();
    let (candidates, statuses) = cleanup::scan(&config.policy, true);
    let schedule_active = config.schedule.as_ref().is_some_and(scheduler::is_active);
    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "configured": true,
                "profile": config.profile,
                "policy": config.policy,
                "schedule": config.schedule,
                "schedule_active": schedule_active,
                "detected_categories": categories,
                "planned_operations": planned_operations(&config.policy),
                "candidates": candidates,
                "scan_status": statuses
            }))?
        );
        return Ok(());
    }

    println!("CapyClean setup");
    println!("  Profiles: {}", config.profile.join(", "));
    println!(
        "  Policy: {} (approved {})",
        config.policy.name, config.policy.approved_at
    );
    match &config.schedule {
        Some(schedule) => println!(
            "  Schedule: {} at {} local time ({})",
            if schedule.enabled {
                "enabled"
            } else {
                "paused"
            },
            schedule.at,
            if schedule_active {
                "active"
            } else {
                "not active / needs attention"
            }
        ),
        None => println!("  Schedule: not configured"),
    }
    println!("\nConfigured cleanup categories:");
    for category in &categories {
        if config.policy.categories.iter().any(|id| id == category.id) {
            let age = config
                .policy
                .age_hours
                .get(category.id)
                .map(|hours| format!("; age threshold {} hours", hours))
                .unwrap_or_default();
            println!(
                "  {}{}{} — {}",
                category.id,
                age,
                if category.available {
                    ""
                } else {
                    " [currently unavailable]"
                },
                category.description
            );
        }
    }
    if config
        .policy
        .categories
        .iter()
        .any(|id| id == "project-artifacts")
    {
        println!("\nProject/worktree roots:");
        if config.policy.project_roots.is_empty() {
            println!("  (none configured; project-artifact cleanup will be skipped)");
        } else {
            for root in &config.policy.project_roots {
                println!("  {}", root.display());
            }
        }
    }
    if config.policy.categories.is_empty() {
        println!("  (none; no cleanup can run)");
    }
    print_preview(&config.policy, &candidates, &statuses, true);
    Ok(())
}
