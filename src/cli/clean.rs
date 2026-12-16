use super::{display::print_preview, prompt::confirm};
use anyhow::{anyhow, Context, Result};
use capyclean::{
    cleanup::{self, Candidate},
    config::Config,
};
use serde_json::to_value;
use std::io::IsTerminal;

pub(super) fn run(policy_name: &str, dry_run: bool, yes: bool) -> Result<()> {
    if policy_name != "daily" {
        return Err(anyhow!("unknown policy {policy_name:?}"));
    }
    if !dry_run {
        capyclean::config::require_unprivileged()?;
    }
    let config = Config::load().context("load approved policy; run `capyclean setup` first")?;
    if config.policy.approved_at.is_empty() || config.policy.categories.is_empty() {
        return Err(anyhow!(
            "no cleanup categories have been approved; run `capyclean setup`"
        ));
    }

    let (candidates, statuses) = cleanup::scan(&config.policy, true);
    print_preview(&config.policy, &candidates, &statuses, true);
    let candidates = sortable_candidates(candidates);
    if dry_run {
        return Ok(());
    }
    if candidates.is_empty() {
        println!("No eligible cleanup candidates.");
        return Ok(());
    }
    if !yes && !std::io::stdin().is_terminal() {
        println!("Non-interactive invocation: preview only. Re-run with --yes to execute the approved policy.");
        return Ok(());
    } else if !yes && !confirm("Permanently clean these eligible items using the approved policy?")?
    {
        println!("Cleanup cancelled.");
        return Ok(());
    }

    let _cleanup_lock = Config::acquire_cleanup_lock()?;
    let (fresh_candidates, fresh_statuses) = cleanup::scan(&config.policy, true);
    let fresh_candidates = sortable_candidates(fresh_candidates);
    print_preview(&config.policy, &fresh_candidates, &fresh_statuses, true);
    if fresh_candidates.is_empty() {
        println!("No eligible cleanup candidates.");
        return Ok(());
    }
    if !yes && to_value(&fresh_candidates)? != to_value(&candidates)? {
        println!("\nCandidates changed since the earlier preview. Review the current state:");
        if !confirm("Proceed with this updated cleanup preview?")? {
            println!("Cleanup cancelled.");
            return Ok(());
        }
    }

    let outcomes = cleanup::execute(&config.policy, &fresh_candidates);
    for outcome in &outcomes {
        let reclaimed = outcome
            .estimated_reclaimed_bytes
            .map(super::display::format_bytes)
            .unwrap_or_else(|| "unknown".into());
        println!(
            "{}: {} ({} candidate(s), estimated reclaim {}){}",
            outcome.category,
            outcome.status,
            outcome.previewed_candidates,
            reclaimed,
            outcome
                .detail
                .as_deref()
                .map(|detail| format!(": {detail}"))
                .unwrap_or_default()
        );
    }
    config.append_history(&outcomes)?;
    if outcomes.iter().any(|outcome| outcome.status == "failed") {
        return Err(anyhow!(
            "one or more cleanup categories failed; see results above"
        ));
    }
    Ok(())
}

fn sortable_candidates(candidates: Vec<Candidate>) -> Vec<Candidate> {
    let mut candidates: Vec<_> = candidates
        .into_iter()
        .filter(|candidate| candidate.category != "trash-report")
        .collect();
    candidates.sort_by(|left, right| {
        (&left.category, &left.resource).cmp(&(&right.category, &right.resource))
    });
    candidates
}
