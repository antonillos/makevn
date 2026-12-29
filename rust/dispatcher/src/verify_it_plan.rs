use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

const CACHE_CONTROL: &[u8] = b"-Dmaven.build.cache.enabled";
const FALLBACK_PROPERTIES: &[&str] = &[
    "-DskipUTs",
    "-Dskip.unit.tests=true",
    "-DfailIfNoTests=false",
    "-Dmaven.test.failure.ignore=false",
    "-Dmaven.build.cache.enabled=false",
];

pub(crate) fn plan(args: &[OsString]) -> Result<Vec<OsString>, String> {
    let [base, executable, containers, mode, rest @ ..] = args else {
        return Err("Missing verify-it planner arguments".into());
    };
    let mut argv = Vec::new();
    if !containers.is_empty() {
        let mut env_assignment = OsString::from("LOCAL_CONTAINERS=");
        env_assignment.push(containers);
        argv.extend([OsString::from("env"), env_assignment]);
    }
    argv.push(executable.clone());

    let pom = Path::new(base).join("pom.xml").into_os_string();
    match (mode.as_bytes(), rest) {
        (b"workflow", [invocation, extra @ ..]) => {
            argv.extend([OsString::from("-f"), pom]);
            argv.extend(workflow_args(invocation).map(OsStr::to_owned));
            argv.push("-Dmaven.build.cache.enabled=false".into());
            argv.extend_from_slice(extra);
        }
        (b"fallback", [cli, props, coverage, extra @ ..]) => {
            let cli_line = cli
                .as_bytes()
                .split(|byte| *byte == b'\n')
                .next()
                .unwrap_or_default();
            argv.extend(words(OsStr::from_bytes(cli_line), b" \t").map(OsStr::to_owned));
            argv.extend([OsString::from("-f"), pom, OsString::from("verify")]);
            argv.extend(
                fallback_properties(props, coverage)
                    .into_iter()
                    .map(OsStr::to_owned),
            );
            argv.extend_from_slice(extra);
        }
        _ => return Err("Invalid verify-it planner mode or arguments".into()),
    }
    Ok(argv)
}

fn words<'a>(value: &'a OsStr, separators: &'a [u8]) -> impl Iterator<Item = &'a OsStr> {
    value
        .as_bytes()
        .split(move |byte| separators.contains(byte))
        .filter(|word| !word.is_empty())
        .map(OsStr::from_bytes)
}

fn property_name(word: &[u8]) -> &[u8] {
    word.split(|byte| *byte == b'=').next().unwrap_or(word)
}

fn workflow_args(invocation: &OsStr) -> impl Iterator<Item = &OsStr> {
    let mut tokens = words(invocation, b" \t\n").skip(1);
    std::iter::from_fn(move || {
        while let Some(token) = tokens.next() {
            match property_name(token.as_bytes()) {
                b"-f" | b"--file" if !token.as_bytes().contains(&b'=') => {
                    tokens.next();
                }
                CACHE_CONTROL
                | b"-DskipIT"
                | b"-DskipITs"
                | b"-DskipITests"
                | b"-DskipIntegrationTests"
                | b"-DskipFailsafeTests"
                | b"-Dmaven.failsafe.skip" => {}
                b"install" if token == "install" => return Some(OsStr::new("verify")),
                _ => return Some(token),
            }
        }
        None
    })
}

fn fallback_properties<'a>(props: &'a OsStr, coverage: &'a OsStr) -> Vec<&'a OsStr> {
    let configured = words(props, b" \t\n")
        .filter(|word| property_name(word.as_bytes()) != CACHE_CONTROL)
        .chain(words(coverage, b" \t\n"))
        .filter(|word| !word.as_bytes().windows(3).any(|window| window == b"${{"));
    let mut result = Vec::new();
    for word in configured.chain(FALLBACK_PROPERTIES.iter().map(OsStr::new)) {
        if !result.contains(&word) {
            result.push(word);
        }
    }
    result
}

#[cfg(test)]
#[path = "verify_it_plan_test.rs"]
mod tests;
