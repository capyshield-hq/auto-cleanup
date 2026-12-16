use super::policy::planned_operations;
use capyclean::{
    cleanup::{Candidate, Status},
    config::Policy,
};

pub(super) fn print_preview(
    policy: &Policy,
    candidates: &[Candidate],
    statuses: &[Status],
    approved: bool,
) {
    println!(
        "\n{} cleanup plan:",
        if approved { "Approved" } else { "Potential" }
    );
    for operation in planned_operations(policy) {
        println!("  {}: {}", operation.category, operation.operation);
    }
    println!("\nCurrent preview (read-only; sizes are estimates):");
    if candidates.is_empty() {
        println!("  No eligible items found.");
    }
    for item in candidates {
        let size = item
            .size_bytes
            .map(format_bytes)
            .unwrap_or_else(|| "unknown size".into());
        let age = item
            .age_hours
            .map(|hours| format!(", {}h old", hours))
            .unwrap_or_default();
        println!(
            "  [{}] {} — {}{}; {}",
            item.risk, item.category, size, age, item.reason
        );
        println!("      {}", item.resource);
    }
    for status in statuses {
        if status.status != "ready" && status.status != "no_candidates" {
            println!(
                "  [{}] {}{}",
                status.status,
                status.category,
                status
                    .reason
                    .as_deref()
                    .map(|reason| format!(": {reason}"))
                    .unwrap_or_default()
            );
        }
    }
}

pub(super) fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    format!("{size:.1} {}", UNITS[unit])
}
