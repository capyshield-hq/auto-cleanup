use super::{
    display::print_preview,
    policy::{default_policy, planned_operations},
    prompt::{collect_project_roots, confirm, parse_list, prompt},
};
use anyhow::{anyhow, Context, Result};
use capyclean::{
    catalog, cleanup,
    config::{Config, Policy, Schedule, CONFIG_VERSION},
    scheduler,
};
use chrono::Utc;
use std::collections::BTreeMap;

pub(super) fn run() -> Result<()> {
    capyclean::config::require_unprivileged()?;
    super::prompt::require_terminal()?;
    let existing = if Config::path()?.exists() {
        Some(Config::load().context("load existing CapyClean configuration")?)
    } else {
        None
    };
    println!("CapyClean setup");
    println!("Setup only scans and saves a policy; it does not clean files.");
    if let Some(config) = &existing {
        println!("This replaces the saved cleanup policy.");
        if let Some(schedule) = &config.schedule {
            println!(
                "The existing {} schedule at {} will be preserved and will use the updated policy.",
                schedule.backend, schedule.at
            );
        }
        if !confirm("Continue and replace the saved policy?")? {
            println!("Existing configuration left unchanged.");
            return Ok(());
        }
    } else {
        println!("No schedule is created unless you opt in.");
    }
    println!("Discovery and previews stay on this device; no telemetry is sent.");
    println!("Choose profile(s): software, devops, devsecops, mobile, data, custom, skip. Separate multiple choices with commas.");
    let profiles = parse_list(&prompt("Profiles [custom]: ")?);
    let profiles = if profiles.is_empty() {
        vec!["custom".to_string()]
    } else {
        profiles
    };
    for profile in &profiles {
        if ![
            "software",
            "devops",
            "devsecops",
            "mobile",
            "data",
            "custom",
            "skip",
        ]
        .contains(&profile.as_str())
        {
            return Err(anyhow!("unknown profile {profile:?}"));
        }
    }

    let categories = catalog::discover();
    let suggestions = catalog::profile_suggestions(&profiles);
    println!("\nDetected cleanup categories:");
    for category in &categories {
        let availability = if category.available {
            "available".to_string()
        } else {
            format!(
                "unavailable: {}",
                category.reason.as_deref().unwrap_or("not detected")
            )
        };
        let recommended = if suggestions.iter().any(|id| id == category.id) {
            " (suggested)"
        } else {
            ""
        };
        let kind = if category.cleanable {
            ""
        } else {
            " [report only]"
        };
        println!(
            "  {:28} {}{}{}",
            category.id, availability, recommended, kind
        );
        println!("    {}", category.description);
    }
    let preview_policy = default_policy();
    let (preview_candidates, preview_statuses) = cleanup::scan(&preview_policy, true);
    print_preview(
        &preview_policy,
        &preview_candidates,
        &preview_statuses,
        false,
    );
    println!("\nRole suggestions do not enable cleanup. Explicitly select categories to approve.");
    let selected = parse_list(&prompt(
        "Approve category IDs (comma-separated; blank for none): ",
    )?);
    let project_roots = if selected.iter().any(|id| id == "project-artifacts") {
        collect_project_roots()?
    } else {
        Vec::new()
    };
    let mut ages = BTreeMap::new();
    for id in &selected {
        let category = categories
            .iter()
            .find(|category| category.id == id)
            .ok_or_else(|| anyhow!("unknown category {id:?}"))?;
        if !category.cleanable {
            return Err(anyhow!("{id} is report-only and cannot be approved"));
        }
        if !category.available {
            return Err(anyhow!(
                "{id} is unavailable: {}",
                category.reason.as_deref().unwrap_or("unknown reason")
            ));
        }
        if matches!(
            id.as_str(),
            "temp"
                | "docker-dangling-images"
                | "docker-old-images"
                | "docker-old-containers"
                | "docker-builder-cache"
                | "project-artifacts"
                | "browser-cache"
                | "trash-cleanup"
        ) {
            let answer = prompt(&format!("Minimum age for {id} in days [7]: "))?;
            let days = if answer.trim().is_empty() {
                7
            } else {
                answer
                    .trim()
                    .parse::<u32>()
                    .context("age must be a whole number of days")?
            };
            if !(1..=365).contains(&days) {
                return Err(anyhow!("age must be between 1 and 365 days"));
            }
            ages.insert(id.clone(), days * 24);
        }
    }
    let mut config = Config {
        version: CONFIG_VERSION,
        profile: profiles,
        policy: Policy {
            name: "daily".into(),
            categories: selected,
            age_hours: ages,
            project_roots,
            approved_at: Utc::now().to_rfc3339(),
        },
        schedule: existing.as_ref().and_then(|saved| saved.schedule.clone()),
    };
    if config.policy.categories.is_empty() && config.schedule.is_some() {
        return Err(anyhow!(
            "cannot clear all categories while a schedule exists; pause/remove the schedule first"
        ));
    }
    let (selected_candidates, selected_statuses) = cleanup::scan(&config.policy, true);
    println!("\nPreview of the selected policy and roots:");
    print_preview(
        &config.policy,
        &selected_candidates,
        &selected_statuses,
        false,
    );
    if !confirm("Save this approved cleanup policy?")? {
        println!("Policy left unchanged.");
        return Ok(());
    }
    config.policy.approved_at = Utc::now().to_rfc3339();
    config.save()?;
    println!(
        "Saved policy with {} approved category/categories.",
        config.policy.categories.len()
    );
    if config.policy.categories.is_empty() {
        println!("No cleanup is enabled. Run `capyclean setup` again to approve categories.");
        return Ok(());
    }
    if config.schedule.is_some() {
        println!("Existing schedule preserved. Use `capyclean schedule set` to change it.");
        return Ok(());
    }
    if !confirm("Set up a daily cleanup schedule now?")? {
        println!("No schedule installed. Preview with `capyclean status` or `capyclean scan --policy daily`.");
        return Ok(());
    }
    let at = prompt("Local run time [03:00]: ")?;
    let at = if at.trim().is_empty() {
        "03:00"
    } else {
        at.trim()
    };
    let backend = super::schedule::preferred_scheduler().or_else(|| {
        println!(
            "No native user scheduler detected; choose cron explicitly or press Enter to skip."
        );
        None
    });
    let backend = match backend {
        Some(backend) => backend,
        None => {
            let answer = prompt("Scheduler backend (cron or blank to skip): ")?;
            if answer.trim().is_empty() {
                return Ok(());
            }
            answer.trim().to_string()
        }
    };
    println!(
        "Will schedule these approved categories daily at {at} local time using {backend}: {}",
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
    if !confirm("Install this schedule?")? {
        println!("Policy saved; no schedule installed.");
        return Ok(());
    }
    scheduler::install(&backend, at)?;
    config.schedule = Some(Schedule {
        backend: backend.clone(),
        at: at.into(),
        enabled: true,
    });
    config.save()?;
    println!("Daily schedule installed using {backend} at {at} local time.");
    Ok(())
}
