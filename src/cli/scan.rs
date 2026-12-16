use super::{
    display::print_preview,
    policy::{default_policy, planned_operations},
};
use anyhow::{anyhow, Result};
use capyclean::{cleanup, config::Config};

pub(super) fn run(json_output: bool, policy_name: Option<&str>) -> Result<()> {
    let policy = if let Some(name) = policy_name {
        if name != "daily" {
            return Err(anyhow!("unknown policy {name:?}"));
        }
        Config::load()?.policy
    } else {
        default_policy()
    };
    let (candidates, statuses) = cleanup::scan(&policy, true);
    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "platform": std::env::consts::OS,
                "architecture": std::env::consts::ARCH,
                "policy": policy,
                "planned_operations": planned_operations(&policy),
                "candidates": candidates,
                "categories": statuses
            }))?
        );
    } else {
        print_preview(&policy, &candidates, &statuses, policy_name.is_some());
    }
    Ok(())
}
