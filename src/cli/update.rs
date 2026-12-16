use anyhow::{anyhow, bail, Context, Result};
use std::{
    env, fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const REPOSITORY: &str = "capyshield-hq/capyclean";

pub(super) fn run() -> Result<()> {
    capyclean::config::require_unprivileged()?;
    let target = release_target()?;
    let executable = env::current_exe()
        .context("locate the running CapyClean executable")?
        .canonicalize()
        .context("resolve the running CapyClean executable")?;
    let install_dir = executable
        .parent()
        .ok_or_else(|| anyhow!("the running executable has no parent directory"))?;
    if !executable.is_file() {
        bail!("the running executable is not a regular file");
    }

    require_command("curl")?;
    let latest = latest_release_version()?;
    let latest_key = version_key(&latest)
        .ok_or_else(|| anyhow!("GitHub returned an invalid release version: {latest}"))?;
    let current = env!("CARGO_PKG_VERSION");
    let current_key = version_key(current)
        .ok_or_else(|| anyhow!("the installed CapyClean version is invalid: {current}"))?;
    if latest == current {
        println!("CapyClean {current} is already up to date.");
        return Ok(());
    }
    if latest_key < current_key {
        bail!("latest release {latest} is older than this installation ({current})");
    }
    let checksum_tool = if command_exists("sha256sum") {
        "sha256sum"
    } else if command_exists("shasum") {
        "shasum"
    } else {
        bail!("a SHA-256 utility (sha256sum or shasum) is required");
    };
    require_command("tar")?;

    let archive_name = format!("capyclean-{target}.tar.gz");
    let release_url =
        format!("https://github.com/{REPOSITORY}/releases/download/v{latest}/{archive_name}");
    let temporary = UpdateTempDir::create(install_dir)?;
    let archive = temporary.path().join(&archive_name);
    let checksum = temporary.path().join(format!("{archive_name}.sha256"));

    download(&release_url, &archive)?;
    download(&format!("{release_url}.sha256"), &checksum)?;
    let expected = parse_checksum(&fs::read_to_string(&checksum)?, &archive_name)?;
    let actual = hash_file(checksum_tool, &archive)?;
    if !actual.eq_ignore_ascii_case(&expected) {
        bail!("release archive checksum verification failed");
    }

    verify_archive(&archive, temporary.path())?;
    let updated = temporary.path().join("capyclean");
    verify_binary_file(&updated)?;
    fs::set_permissions(&updated, fs::Permissions::from_mode(0o755))
        .context("set permissions on the verified release binary")?;
    fs::rename(&updated, &executable).with_context(|| {
        format!(
            "atomically replace {} (check that the install directory is writable)",
            executable.display()
        )
    })?;
    println!("Updated CapyClean from {current} to {latest}.");
    Ok(())
}

fn release_target() -> Result<&'static str> {
    match (env::consts::OS, env::consts::ARCH) {
        ("linux", "x86_64") => Ok("x86_64-unknown-linux-gnu"),
        ("linux", "aarch64") => Ok("aarch64-unknown-linux-gnu"),
        ("macos", "x86_64") => Ok("x86_64-apple-darwin"),
        ("macos", "aarch64") => Ok("aarch64-apple-darwin"),
        (os, arch) => bail!("self-update is unsupported on {os} {arch}"),
    }
}

fn require_command(name: &str) -> Result<()> {
    if command_exists(name) {
        Ok(())
    } else {
        bail!("required command not found: {name}")
    }
}

fn command_exists(name: &str) -> bool {
    Command::new(name).arg("--version").output().is_ok()
}

fn latest_release_version() -> Result<String> {
    let url = format!("https://api.github.com/repos/{REPOSITORY}/releases/latest");
    let output = Command::new("curl")
        .args(["--fail", "--location", "--silent", "--show-error", &url])
        .output()
        .context("fetch latest GitHub release metadata")?;
    ensure_success(&output, "fetch latest GitHub release metadata")?;
    let release: serde_json::Value =
        serde_json::from_slice(&output.stdout).context("parse latest GitHub release metadata")?;
    let tag = release
        .get("tag_name")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| anyhow!("GitHub release metadata does not include a tag name"))?;
    let version = tag
        .strip_prefix('v')
        .ok_or_else(|| anyhow!("GitHub release tag has an unexpected format: {tag}"))?;
    if version_key(version).is_none() {
        bail!("GitHub release tag has an invalid version: {tag}");
    }
    Ok(version.to_string())
}

fn download(url: &str, destination: &Path) -> Result<()> {
    let output = Command::new("curl")
        .args([
            "--fail",
            "--location",
            "--silent",
            "--show-error",
            url,
            "--output",
        ])
        .arg(destination)
        .output()
        .context("start curl to download the release")?;
    ensure_success(&output, "download release asset")
}

fn hash_file(tool: &str, path: &Path) -> Result<String> {
    let mut command = Command::new(tool);
    if tool == "shasum" {
        command.args(["-a", "256"]);
    }
    let output = command
        .arg(path)
        .output()
        .with_context(|| format!("run {tool} to verify the release"))?;
    ensure_success(&output, "calculate release archive checksum")?;
    output
        .stdout
        .split(|byte| byte.is_ascii_whitespace())
        .next()
        .filter(|value| !value.is_empty())
        .map(|value| String::from_utf8_lossy(value).into_owned())
        .ok_or_else(|| anyhow!("{tool} returned an empty checksum"))
}

fn parse_checksum(contents: &str, expected_filename: &str) -> Result<String> {
    let mut lines = contents.lines();
    let line = lines
        .next()
        .ok_or_else(|| anyhow!("release checksum file is empty"))?;
    if lines.next().is_some() {
        bail!("release checksum file contains unexpected entries");
    }
    let mut fields = line.split_whitespace();
    let checksum = fields
        .next()
        .ok_or_else(|| anyhow!("release checksum is missing"))?;
    let filename = fields
        .next()
        .ok_or_else(|| anyhow!("release checksum filename is missing"))?
        .trim_start_matches('*');
    if fields.next().is_some()
        || checksum.len() != 64
        || !checksum.bytes().all(|byte| byte.is_ascii_hexdigit())
        || filename != expected_filename
    {
        bail!("release checksum metadata is invalid");
    }
    Ok(checksum.to_string())
}

fn verify_archive(archive: &Path, directory: &Path) -> Result<()> {
    let listing = Command::new("tar")
        .args(["-tzf"])
        .arg(archive)
        .output()
        .context("inspect release archive")?;
    ensure_success(&listing, "inspect release archive")?;
    if String::from_utf8_lossy(&listing.stdout).trim() != "capyclean" {
        bail!("release archive contains unexpected paths");
    }
    let extraction = Command::new("tar")
        .args(["-xzf"])
        .arg(archive)
        .arg("-C")
        .arg(directory)
        .output()
        .context("extract release binary")?;
    ensure_success(&extraction, "extract release binary")?;
    Ok(())
}

fn verify_binary_file(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path).context("inspect extracted release binary")?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        bail!("release archive does not contain a regular CapyClean executable");
    }
    if metadata.permissions().mode() & 0o111 == 0 {
        bail!("release archive binary is not executable");
    }
    Ok(())
}

fn version_key(version: &str) -> Option<(u64, u64, u64)> {
    let version = version.split(['-', '+']).next()?;
    let mut components = version.split('.');
    let major = components.next()?.parse().ok()?;
    let minor = components.next()?.parse().ok()?;
    let patch = components.next()?.parse().ok()?;
    if components.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn ensure_success(output: &Output, action: &str) -> Result<()> {
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if stderr.is_empty() {
        bail!("{action} failed with status {}", output.status);
    }
    bail!("{action} failed: {stderr}")
}

struct UpdateTempDir(PathBuf);

impl UpdateTempDir {
    fn create(parent: &Path) -> Result<Self> {
        for attempt in 0..10 {
            let path = parent.join(format!(
                ".capyclean-update-{}-{attempt}",
                std::process::id()
            ));
            match fs::create_dir(&path) {
                Ok(()) => {
                    if let Err(error) =
                        fs::set_permissions(&path, fs::Permissions::from_mode(0o700))
                    {
                        let context =
                            format!("secure temporary update directory {}", path.display());
                        return match fs::remove_dir_all(&path) {
                            Ok(()) => Err(error).context(context),
                            Err(cleanup_error) => Err(anyhow!(
                                "{context}: {error}; failed to remove temporary directory: {cleanup_error}"
                            )),
                        };
                    }
                    return Ok(Self(path));
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(error).with_context(|| {
                        format!("create temporary update directory {}", path.display())
                    })
                }
            }
        }
        bail!("could not create a unique temporary update directory")
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for UpdateTempDir {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!(
                "capyclean: could not remove temporary update directory {}: {error}",
                self.0.display()
            );
        }
    }
}
