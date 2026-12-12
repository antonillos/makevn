use super::*;
use serde_json::json;
use std::collections::BTreeMap;
use std::process::Output;
use std::rc::Rc;

type Runner = Rc<dyn Fn(&Path, &[&str]) -> Option<Output>>;
thread_local! {
    static TEST_RUNNER: std::cell::RefCell<Option<Runner>> = const { std::cell::RefCell::new(None) };
}

pub(super) fn installed_runner() -> Option<Runner> {
    TEST_RUNNER.with(|cell| cell.borrow().clone())
}

fn set_test_runner(runner: Option<Runner>) {
    TEST_RUNNER.with(|cell| *cell.borrow_mut() = runner);
}

/// A fake runner covering the whole chain in any environment: compose
/// version probes, model resolution, container listings, and context
/// inspection are answered from fixtures keyed by the requested argv.
pub(crate) fn fake_chain(
    model: &Value,
    records: &[Value],
) -> impl Fn(&Path, &[&str]) -> Option<Output> {
    let model = model.clone();
    let records = records.to_vec();
    move |repo, argv| {
        let directory = repo.to_path_buf();
        let value = match argv {
            ["docker-compose", "version", "--short"] | ["docker", "compose", "version"] => {
                "v2.39.2\n"
            }
            ["docker-compose", "-f", compose, "config", "--format", "json"]
            | ["docker", "compose", "-f", compose, "config", "--format", "json"] => {
                // The doctor diagnostics resolve with Compose default
                // discovery when no environment file is configured.
                assert!(Path::new(compose).is_file(), "{compose}");
                return answered(&directory, argv, model.to_string().as_bytes());
            }
            ["docker-compose", "--env-file", env, "-f", compose, "config", "--format", "json"]
            | ["docker", "compose", "--env-file", env, "-f", compose, "config", "--format", "json"] =>
            {
                // Compose substitutes each proposed variable with the value
                // the candidate environment file selects.
                assert!(Path::new(compose).is_file(), "{compose}");
                let text = std::fs::read_to_string(env).unwrap_or_default();
                let substituted = substituted_model(&model, &text);
                eprintln!("DEBUG substituted: {substituted}");
                return answered(&directory, argv, substituted.as_bytes());
            }
            ["docker", "ps", "-q"] => "abc123\ndef456\n",
            ["docker", "inspect", _, _] => {
                return answered(
                    &directory,
                    argv,
                    serde_json::to_vec(&records).unwrap().as_slice(),
                )
            }
            ["docker", "context", "inspect", "--format", "{{.Endpoints.docker.Host}}", ..]
                if argv.len() > 5 =>
            {
                "unix:///fake/docker.sock\n"
            }
            ["docker", "context", "inspect", "--format", "{{.Endpoints.docker.Host}}"] => {
                "unix:///fake/docker.sock\n"
            }
            _ => {
                eprintln!("fake runner missed argv: {argv:?}");
                return None;
            }
        };
        Some(Output {
            status: std::os::unix::process::ExitStatusExt::from_raw(0),
            stdout: value.as_bytes().to_vec(),
            stderr: Vec::new(),
        })
    }
}

/// The fixture model with every `${VAR}` published port substituted from
/// the candidate environment text, like compose does before reporting.
fn substituted_model(model: &Value, env_text: &str) -> String {
    let values: BTreeMap<String, u16> = env_text
        .lines()
        .filter_map(|line| {
            let (name, value) = line.split_once('=')?;
            let trimmed = value.trim();
            (valid_env_name(name) && !trimmed.is_empty())
                .then(|| name.to_string())
                .zip(trimmed.parse::<u16>().ok())
        })
        .collect();
    let mut rebuilt = model.clone();
    for service in rebuilt["services"]
        .as_object_mut()
        .into_iter()
        .flat_map(|services| services.values_mut())
    {
        for entry in service["ports"]
            .as_array_mut()
            .map(Vec::as_mut_slice)
            .unwrap_or_default()
        {
            let published = entry["published"].as_str().unwrap_or_default();
            let name = published.trim_start_matches("${").trim_end_matches('}');
            if let Some(port) = values.get(name) {
                entry["published"] = json!(port.to_string());
            }
        }
    }
    serde_json::to_string(&rebuilt).unwrap()
}

fn valid_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(first) if first.is_ascii_uppercase() || first == '_')
        && chars.all(|char| char.is_ascii_alphanumeric() || char == '_')
}

fn answered(repo: &Path, argv: &[&str], stdout: &[u8]) -> Option<Output> {
    let _ = repo;
    let _ = argv;
    Some(Output {
        status: std::os::unix::process::ExitStatusExt::from_raw(0),
        stdout: stdout.to_vec(),
        stderr: Vec::new(),
    })
}

pub(crate) struct Scoped(Rc<dyn Fn(&Path, &[&str]) -> Option<Output>>);

impl Scoped {
    pub(crate) fn install(runner: impl Fn(&Path, &[&str]) -> Option<Output> + 'static) -> Self {
        let shared = Rc::new(runner);
        set_test_runner(Some(shared.clone()));
        Self(shared)
    }
}

impl Drop for Scoped {
    fn drop(&mut self) {
        set_test_runner(None);
    }
}
