use anyhow::{anyhow, Context, Result};
use std::{
    collections::HashSet,
    fs,
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
};

pub(super) fn parse_list(value: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    value
        .split(',')
        .map(|item| item.trim().to_ascii_lowercase())
        .filter(|item| !item.is_empty() && seen.insert(item.clone()))
        .collect()
}

pub(super) fn collect_project_roots() -> Result<Vec<PathBuf>> {
    println!(
        "Project scanning is limited to roots you list. CapyClean will consider only known generated folders inside recognized projects; it never deletes the project or AI-agent history."
    );
    println!(
        "For AI coding agents, enter the project/worktree directory that contains their checkouts."
    );
    let input = prompt("Project/worktree root paths (comma-separated absolute paths): ")?;
    let entries: Vec<_> = input
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .collect();
    if entries.is_empty() {
        return Err(anyhow!(
            "at least one project root is required for project-artifacts"
        ));
    }
    if entries.len() > 20 {
        return Err(anyhow!("at most 20 project roots may be configured"));
    }

    let home = dirs::home_dir()
        .ok_or_else(|| anyhow!("cannot locate home directory"))?
        .canonicalize()
        .context("resolve home directory")?;
    let mut roots: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let path = PathBuf::from(entry);
        if !path.is_absolute() {
            return Err(anyhow!("project root must be an absolute path: {entry}"));
        }
        let metadata = fs::symlink_metadata(&path)
            .with_context(|| format!("inspect project root {}", path.display()))?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(anyhow!(
                "project root must be a real directory, not a symlink: {}",
                path.display()
            ));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if metadata.uid() != unsafe { libc::getuid() } {
                return Err(anyhow!(
                    "project root must be owned by the current user: {}",
                    path.display()
                ));
            }
        }
        let canonical = path
            .canonicalize()
            .with_context(|| format!("resolve project root {}", path.display()))?;
        if canonical == Path::new("/") || canonical == home {
            return Err(anyhow!(
                "cannot use the filesystem root or home directory as a project root"
            ));
        }
        if roots
            .iter()
            .any(|existing| existing.starts_with(&canonical) || canonical.starts_with(existing))
        {
            return Err(anyhow!(
                "project roots must not overlap: {}",
                canonical.display()
            ));
        }
        roots.push(canonical);
    }
    Ok(roots)
}

pub(super) fn prompt(label: &str) -> Result<String> {
    print!("{label}");
    io::stdout().flush().context("flush prompt")?;
    let mut value = String::new();
    io::stdin().read_line(&mut value).context("read input")?;
    Ok(value.trim().to_string())
}

pub(super) fn confirm(question: &str) -> Result<bool> {
    require_terminal()?;
    Ok(matches!(
        prompt(&format!("{question} [y/N]: "))?
            .to_ascii_lowercase()
            .as_str(),
        "y" | "yes"
    ))
}

pub(super) fn require_terminal() -> Result<()> {
    if !io::stdin().is_terminal() {
        return Err(anyhow!("this action requires an interactive terminal"));
    }
    Ok(())
}
