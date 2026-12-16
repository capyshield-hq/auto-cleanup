use capyclean::{catalog, config::Policy};
use std::collections::BTreeMap;

pub(super) fn default_policy() -> Policy {
    let categories = catalog::CATEGORIES
        .iter()
        .filter(|category| category.cleanable)
        .map(|category| category.id.to_string())
        .collect();
    let mut age_hours = BTreeMap::new();
    for id in [
        "temp",
        "docker-dangling-images",
        "docker-old-images",
        "docker-old-containers",
        "docker-builder-cache",
        "project-artifacts",
        "browser-cache",
        "trash-cleanup",
    ] {
        age_hours.insert(id.to_string(), 168);
    }
    Policy {
        name: "daily".into(),
        categories,
        age_hours,
        project_roots: Vec::new(),
        approved_at: String::new(),
    }
}

#[derive(serde::Serialize)]
pub(super) struct PlannedOperation {
    pub(super) category: String,
    pub(super) age_threshold_hours: Option<u32>,
    pub(super) operation: String,
}

pub(super) fn planned_operations(policy: &Policy) -> Vec<PlannedOperation> {
    policy
        .categories
        .iter()
        .map(|category| {
            let age = policy.age_hours.get(category).copied();
            let hours = age.unwrap_or(168);
            let operation = match category.as_str() {
                "temp" => format!(
                    "remove only user-owned regular files in /tmp older than {hours} hours after lsof confirms they are not open"
                ),
                "npm-cache" => "npm cache clean --force (clears the native npm cache)".into(),
                "pip-cache" => "pip cache purge (clears the native pip cache)".into(),
                "go-build-cache" => "go clean -cache (clears the Go build cache)".into(),
                "pnpm-store" => "pnpm store prune (removes unreferenced packages; best used occasionally)".into(),
                "uv-cache" => "uv cache clean (clears the entire uv cache)".into(),
                "yarn-classic-cache" => {
                    "yarn cache clean (clears the global Yarn Classic cache)".into()
                }
                "project-artifacts" => format!(
                    "remove known generated directories (node_modules, target, .venv, etc.) in selected project roots only when all contents are older than {hours} hours and no open files are found"
                ),
                "browser-cache" => format!(
                    "remove recognized browser cache directories only when all contents are older than {hours} hours and no open files are found"
                ),
                "trash-cleanup" => format!(
                    "permanently delete Linux Trash items with valid deletion metadata older than {hours} hours; unknown-age items are preserved"
                ),
                "docker-dangling-images" => {
                    format!("docker image prune --filter until={hours}h --force")
                }
                "docker-old-images" => {
                    format!("docker image prune --all --filter until={hours}h --force")
                }
                "docker-old-containers" => {
                    format!("docker container prune --filter until={hours}h --force")
                }
                "docker-builder-cache" => {
                    format!("docker builder prune --all --filter until={hours}h --force")
                }
                "trash-report" => "report size only; no Trash entries are deleted".into(),
                _ => "unsupported category; no operation will run".into(),
            };
            PlannedOperation {
                category: category.clone(),
                age_threshold_hours: age,
                operation,
            }
        })
        .collect()
}
