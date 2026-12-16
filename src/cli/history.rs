use anyhow::{Context, Result};
use capyclean::config::Config;
use std::{fs, io::ErrorKind};

pub(super) fn run() -> Result<()> {
    let path = Config::path()?.with_file_name("history.jsonl");
    match fs::read_to_string(&path) {
        Ok(contents) if !contents.trim().is_empty() => print!("{contents}"),
        Ok(_) => println!("No cleanup runs recorded."),
        Err(error) if error.kind() == ErrorKind::NotFound => {
            println!("No cleanup runs recorded.")
        }
        Err(error) => return Err(error).with_context(|| format!("read {}", path.display())),
    }
    Ok(())
}
