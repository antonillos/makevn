use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

#[path = "crap/ratchet.rs"]
mod ratchet;
#[path = "crap/shell.rs"]
mod shell;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Options = BTreeMap<String, String>;

#[derive(Debug, Deserialize, Serialize)]
struct Evidence {
    entries: Vec<Entry>,
}

#[derive(Debug, Deserialize, Serialize)]
struct Entry {
    file: String,
    line: usize,
    end_line: Option<usize>,
    function: String,
    cyclomatic: f64,
    coverage: Option<f64>,
    crap: Option<f64>,
    status: Option<String>,
}

fn read_json<T: serde::de::DeserializeOwned>(path: &str) -> Result<T> {
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    std::fs::write(path, serde_json::to_string_pretty(value)? + "\n")?;
    Ok(())
}

fn required<'a>(options: &'a Options, name: &str) -> Result<&'a str> {
    options
        .get(name)
        .map(String::as_str)
        .ok_or_else(|| format!("missing {name}").into())
}

fn run(mut args: impl Iterator<Item = String>) -> Result<bool> {
    let command = args.next().ok_or("expected report or shell")?;
    let options = read_options(args)?;
    match command.as_str() {
        "report" => ratchet::run(&options),
        "shell" => shell::run(&options).map(|()| false),
        "validate-rust" => validate_rust(&options).map(|()| false),
        _ => Err(format!("unknown command {command}").into()),
    }
}

fn read_options(mut args: impl Iterator<Item = String>) -> Result<Options> {
    let mut options = Options::new();
    while let Some(name) = args.next() {
        let value = args
            .next()
            .ok_or_else(|| format!("missing value for {name}"))?;
        options.insert(name, value);
    }
    Ok(options)
}

fn validate_rust(options: &Options) -> Result<()> {
    let evidence: Evidence = read_json(required(options, "--rust")?)?;
    if evidence.entries.is_empty() {
        return Err("cargo-crap produced no Rust entries".into());
    }
    Ok(())
}

fn failure(lines: &str) {
    eprintln!(
        ">>> CRAP failure\n{lines}\nFull evidence: crap-reports artifact (target/crap).\n<<<"
    );
}

fn main() -> ExitCode {
    match run(std::env::args().skip(1)) {
        Ok(failed) => ExitCode::from(u8::from(failed)),
        Err(error) => {
            let message = error
                .to_string()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let message: String = message.chars().take(2_000).collect();
            failure(&format!("Evidence or configuration error: {message}"));
            ExitCode::from(2)
        }
    }
}
