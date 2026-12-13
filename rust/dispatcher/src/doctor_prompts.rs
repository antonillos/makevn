//! The interactive prompt flow of native `makevn doctor`, mirroring the
//! legacy prompt sites in `doctor_snapshot.sh`, `jdk_selection.sh` and
//! `karate_profiles.sh`.
//!
//! Every prompt runs only when stdin and stderr are terminals, the run is
//! not compact and agent output is off. Rejected or interrupted input
//! leaves configuration unchanged; each accepted answer persists through
//! the transactional settings writer, like the legacy CLI prompt helpers.
//!
//! Deliberate divergence from the legacy menus: closed input (EOF) ends
//! the prompt flow and leaves configuration unchanged. The legacy
//! `while true` loops with `makevn_read_choice_into` never observe EOF --
//! the read yields an empty value and the loop reprompts forever -- which
//! hangs the doctor when the terminal closes mid-question.

use crate::doctor_config::update_settings;
use crate::doctor_core::DoctorDiagnosis;
use crate::doctor_setup::{valid_health_url, valid_profiles};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

/// Whether a prompt may run in this invocation at all: the legacy
/// `-t 0 && -t 2 && ! compact && ! agent` gate.
pub(crate) fn prompting_allowed(compact: bool, stdin_tty: bool, stderr_tty: bool) -> bool {
    std::env::var_os("MAKEVN_AGENT_OUTPUT").is_none()
        && std::env::var_os("MAKEVN_MCP_DOCTOR_METADATA_OUT").is_none()
        && std::env::var_os("MAKEVN_MCP_DOCTOR_ANSWERS").is_none()
        && !compact
        && stdin_tty
        && stderr_tty
}

/// The prompt-phase entry point used by the CLI: derive the pending
/// decisions from the collected diagnosis, run the flow, and report
/// whether any answer persisted a change.
pub(crate) fn apply_pending(
    diagnosis: &mut DoctorDiagnosis,
    repo: &Path,
    io: Box<dyn PromptIo>,
) -> Result<bool, String> {
    let pending = pending_decisions(diagnosis);
    PromptFlow::new(io, repo).run_pending(&pending)
}

/// Where prompt questions read from and write to; the test seam.
#[allow(dead_code)] // transcript serves test assertions only
pub(crate) trait PromptIo {
    /// Read one line of user input; None means EOF/interrupt (skip).
    fn read_line(&mut self) -> Option<String>;
    /// Write a prompt or notice to the interaction stream.
    fn write(&mut self, text: &str);
    /// Everything written so far, for assertions on the interaction.
    fn transcript(&self) -> String {
        String::new()
    }
}

/// The real terminal session: stderr for prompts, stdin for answers, the
/// legacy split that keeps prompts away from captured stdout.
pub(crate) struct TerminalPromptIo {
    input: std::io::Stdin,
    output: std::io::Stderr,
}

impl TerminalPromptIo {
    pub(crate) fn new() -> Self {
        Self {
            input: std::io::stdin(),
            output: std::io::stderr(),
        }
    }
}

impl PromptIo for TerminalPromptIo {
    fn read_line(&mut self) -> Option<String> {
        read_answer(&mut self.input.lock())
    }

    fn write(&mut self, text: &str) {
        let _ = self.output.write_all(text.as_bytes());
        let _ = self.output.flush();
    }
}

/// Read one trimmed answer line; None on EOF or a read error, which every
/// prompt treats as "leave configuration unchanged".
pub(crate) fn read_answer(reader: &mut impl BufRead) -> Option<String> {
    let mut line = String::new();
    let read = reader.read_line(&mut line).ok()?;
    (read > 0).then_some(())?;
    Some(line.trim_end_matches(['\n', '\r']).to_owned())
}

/// The pending decisions the snapshot-derived diagnosis produced.
pub(crate) struct PendingDecisions {
    pub(crate) boot_candidates: Vec<PathBuf>,
    pub(crate) e2e_candidates: Vec<PathBuf>,
    pub(crate) local_containers: bool,
    pub(crate) health: bool,
    pub(crate) health_detected: bool,
    pub(crate) suggested_health_url: String,
    pub(crate) karate_profiles: bool,
    pub(crate) karate_candidates: String,
    pub(crate) karate_profiles_value: String,
    pub(crate) karate_profiles_source: String,
    pub(crate) java_homes: Vec<String>,
    pub(crate) java_details: Vec<String>,
    pub(crate) java_recommended: String,
}

/// The ordered interactive flow over one diagnosis.
pub(crate) struct PromptFlow {
    pub(crate) io: Box<dyn PromptIo>,
    repo: PathBuf,
    prompted: bool,
}

impl PromptFlow {
    pub(crate) fn new(io: Box<dyn PromptIo>, repo: &Path) -> Self {
        Self {
            io,
            repo: repo.to_path_buf(),
            prompted: false,
        }
    }

    fn say(&mut self, text: &str) {
        self.io.write(&format!("{text}\n"));
    }

    fn ask(&mut self, text: &str) -> Option<String> {
        self.io.write(text);
        self.io.read_line()
    }

    /// Persist one validated answer; update_settings validates, takes the
    /// config lock itself and never writes when validation fails.
    fn persist(&mut self, setting: &'static str, value: &str) -> Result<(), String> {
        update_settings(
            &self.repo.join(".makevn/config"),
            &[(setting, value.to_owned())],
            None,
        )
        .map_err(|error| error.message())?;
        self.prompted = true;
        Ok(())
    }

    /// Whether this session already persisted at least one answer.
    #[cfg(test)]
    pub(crate) fn prompted(&self) -> bool {
        self.prompted
    }

    /// Print the "saved" notice with the legacy wording.
    fn saved(&mut self, setting: &str) {
        self.say(&format!("Saved to .makevn/config ({setting})."));
    }

    /// Run every pending decision in legacy snapshot order: compose boot,
    /// compose e2e, local containers, health URL, Karate profiles, JDK.
    /// Returns whether any prompt persisted a change.
    pub(crate) fn run_pending(&mut self, pending: &PendingDecisions) -> Result<bool, String> {
        self.prompt_decisions(pending)?;
        Ok(self.prompted)
    }

    /// The pending questions in legacy order; one wrapper per snapshot
    /// flag keeps the order readable and every branch coverable.
    fn prompt_decisions(&mut self, pending: &PendingDecisions) -> Result<(), String> {
        self.compose_menu(
            "Multiple docker-compose.yml files found. Select one:",
            &pending.boot_candidates,
            "MAKEVN_COMPOSE_FILE",
        )?;
        self.compose_menu(
            "Multiple e2e docker-compose.yml files found. Select one:",
            &pending.e2e_candidates,
            "MAKEVN_E2E_COMPOSE_FILE",
        )?;
        self.local_containers_menu_if(pending.local_containers)?;
        self.health_prompt_if(
            pending.health,
            pending.health_detected,
            &pending.suggested_health_url,
        )?;
        self.profiles_prompt_if(
            pending.karate_profiles,
            &pending.karate_candidates,
            &pending.karate_profiles_value,
            &pending.karate_profiles_source,
        )?;
        self.java_menu_if(
            &pending.java_homes,
            &pending.java_details,
            &pending.java_recommended,
        )
    }

    /// The Karate profiles prompt, run only when the snapshot flags it pending.
    fn profiles_prompt_if(
        &mut self,
        pending: bool,
        candidates: &str,
        detected: &str,
        source: &str,
    ) -> Result<(), String> {
        if !pending {
            return Ok(());
        }
        self.profiles_prompt(candidates, detected, source)
    }

    /// The JDK menu, run only with more than one compatible home.
    fn java_menu_if(
        &mut self,
        homes: &[String],
        details: &[String],
        recommended: &str,
    ) -> Result<(), String> {
        if homes.len() < 2 {
            return Ok(());
        }
        self.java_menu(homes, details, recommended)
    }

    /// The local-containers menu, run only when the snapshot flags it pending.
    fn local_containers_menu_if(&mut self, pending: bool) -> Result<(), String> {
        if !pending {
            return Ok(());
        }
        self.local_containers_menu()
    }

    /// The health prompt, run only when the snapshot flags it pending.
    fn health_prompt_if(
        &mut self,
        pending: bool,
        detected: bool,
        suggested: &str,
    ) -> Result<(), String> {
        if !pending {
            return Ok(());
        }
        self.health_prompt(detected, suggested)
    }

    /// The numbered Compose menu: candidates, 0 for none, p for an
    /// absolute existing file path, legacy wording.
    pub(crate) fn compose_menu(
        &mut self,
        title: &str,
        candidates: &[PathBuf],
        setting: &'static str,
    ) -> Result<(), String> {
        if candidates.len() < 2 {
            return Ok(());
        }
        self.say(title);
        for (index, candidate) in candidates.iter().enumerate() {
            self.say(&format!("  [{}] {}", index + 1, candidate.display()));
        }
        loop {
            let Some(answer) = self.ask(&self.compose_menu_prompt(candidates.len())) else {
                return Ok(());
            };
            let Some(selection) = self.compose_answer(&answer, candidates) else {
                self.say("Invalid selection. Try again.");
                continue;
            };
            self.persist(setting, &selection)?;
            self.saved(setting);
            return Ok(());
        }
    }

    /// Resolve one menu answer to a persisted selection; None repeats the
    /// prompt, including a rejected absolute-path submenu.
    fn compose_answer(&mut self, answer: &str, candidates: &[PathBuf]) -> Option<String> {
        if answer == "p" {
            return self.ask_absolute_compose_path();
        }
        match self.compose_number_selection(answer, candidates) {
            ComposeChoice::Selected(value) => Some(value),
            ComposeChoice::Invalid => None,
        }
    }

    pub(crate) fn compose_menu_prompt(&self, count: usize) -> String {
        format!(
            "  [0] None\n  [p] Specify an absolute Compose file path\nEnter number [0-{count}] or p: "
        )
    }

    /// The `p` submenu: an absolute path to an existing file.
    fn ask_absolute_compose_path(&mut self) -> Option<String> {
        let path = self.ask("Absolute Compose file path: ")?;
        (path.starts_with('/') && Path::new(&path).is_file()).then_some(path)
    }

    /// Map a numeric menu answer to `none` or a zero-based candidate.
    fn compose_number_selection(&self, answer: &str, candidates: &[PathBuf]) -> ComposeChoice {
        let Ok(number) = answer.parse::<usize>() else {
            return ComposeChoice::Invalid;
        };
        if number == 0 {
            return ComposeChoice::Selected(String::from("none"));
        }
        match candidates.get(number - 1) {
            Some(candidate) => ComposeChoice::Selected(candidate.to_string_lossy().into_owned()),
            None => ComposeChoice::Invalid,
        }
    }

    /// The LOCAL_CONTAINERS yes/no menu; legacy persists TRUE or empty.
    pub(crate) fn local_containers_menu(&mut self) -> Result<(), String> {
        self.say("Use LOCAL_CONTAINERS=TRUE by default for makevn test/verify commands?");
        self.say("  [1] yes, use local containers");
        self.say("  [2] no, leave LOCAL_CONTAINERS unset unless I export it");
        let Some(answer) = self.numbered_menu(2, "Enter number [1-2]: ") else {
            return Ok(());
        };
        let value = if answer == 1 { "TRUE" } else { "" };
        self.persist("MAKEVN_LOCAL_CONTAINERS", value)?;
        self.saved("MAKEVN_LOCAL_CONTAINERS");
        Ok(())
    }

    /// The shared numbered retry loop: returns only a valid 1..=count
    /// answer, repeats with the legacy wording on anything else.
    fn numbered_menu(&mut self, count: usize, prompt: &str) -> Option<usize> {
        loop {
            let answer = self.ask(prompt)?;
            match answer.parse::<usize>() {
                Ok(number) if (1..=count).contains(&number) => {
                    return Some(number);
                }
                _ => self.say("Invalid selection. Try again."),
            }
        }
    }

    /// The editable health URL: Enter confirms the default, skip leaves
    /// config unchanged, invalid input repeats the legacy guidance.
    /// `detected` selects the legacy wording: an actually detected
    /// endpoint reads "Detected app health URL", a synthesized port/path
    /// suggestion reads "Suggested URL (not verified)".
    pub(crate) fn health_prompt(
        &mut self,
        detected: bool,
        default_url: &str,
    ) -> Result<(), String> {
        self.say(&self.health_prelude(detected, default_url));
        self.say(
            "Edit the URL or press Enter to confirm it; type skip to leave configuration unchanged.",
        );
        loop {
            let Some(answer) = self.ask(&format!("Health URL [{default_url}]: ")) else {
                return Ok(());
            };
            if answer == "skip" {
                return Ok(());
            }
            // Empty input confirms the editable default, like legacy read -i.
            let value = if answer.is_empty() {
                default_url
            } else {
                &answer
            };
            if !valid_health_url(value) {
                self.say("Invalid health URL. Use http:// or https:// without whitespace.");
                continue;
            }
            self.persist("MAKEVN_APP_HEALTH_URL", value)?;
            self.saved("MAKEVN_APP_HEALTH_URL");
            return Ok(());
        }
    }

    fn health_prelude(&self, detected: bool, default_url: &str) -> String {
        if detected {
            format!("Detected app health URL: {default_url}")
        } else if default_url.is_empty() {
            String::from("No application health URL detected. Suggested URL (not verified):")
        } else {
            format!(
                "No application health URL detected. Suggested URL (not verified): {default_url}"
            )
        }
    }

    /// The Karate profiles prompt: editable default, skip unchanged.
    pub(crate) fn profiles_prompt(
        &mut self,
        candidates: &str,
        detected: &str,
        source: &str,
    ) -> Result<(), String> {
        self.say(&format!(
            "Karate Spring profiles: {}",
            if candidates.is_empty() {
                "not detected"
            } else {
                candidates
            }
        ));
        self.say(&format!("Source: {source}"));
        let default_value = if detected.is_empty() {
            "skip"
        } else {
            detected
        };
        loop {
            let Some(answer) = self.ask(&format!(
                "Karate profiles [{default_value}] (skip to leave unchanged): "
            )) else {
                return Ok(());
            };
            // Empty input confirms the editable default; "skip" there or
            // typed leaves configuration unchanged, like the legacy check
            // that runs after the editable default is resolved.
            let value = if answer.is_empty() {
                default_value
            } else {
                &answer
            };
            if value == "skip" {
                return Ok(());
            }
            if !valid_profiles(value) {
                self.say("Invalid profiles: use a comma-separated list of literal profile names. Configuration unchanged.");
                continue;
            }
            self.persist("MAKEVN_KARATE_APP_PROFILES", value)?;
            self.saved("MAKEVN_KARATE_APP_PROFILES");
            return Ok(());
        }
    }

    /// The numbered JDK menu with the recommended home announced; every
    /// candidate line carries the legacy "(version)" suffix.
    pub(crate) fn java_menu(
        &mut self,
        homes: &[String],
        details: &[String],
        recommended: &str,
    ) -> Result<(), String> {
        self.say("Which compatible JDK should this repository use?");
        for (index, home) in homes.iter().enumerate() {
            let detail = details.get(index).map(String::as_str).unwrap_or_default();
            let version = java_version_suffix(detail, home);
            self.say(&format!("  [{}] {home}{version}", index + 1));
        }
        self.say(&format!(
            "Recommended (lowest compatible major): {recommended}"
        ));
        let Some(number) =
            self.numbered_menu(homes.len(), &format!("Enter number [1-{}]: ", homes.len()))
        else {
            return Ok(());
        };
        let home = &homes[number - 1];
        self.persist("MAKEVN_CODE_JAVA_HOME", home)?;
        self.saved("MAKEVN_CODE_JAVA_HOME");
        Ok(())
    }
}

/// The legacy ` (version_line)` suffix of one JDK candidate line, read
/// from the matching `{home}: {version_line}` detail entry.
fn java_version_suffix(detail: &str, home: &str) -> String {
    detail
        .strip_prefix(home)
        .and_then(|rest| rest.strip_prefix(": "))
        .map_or_else(String::new, |version| format!(" ({version})"))
}

/// A compose menu answer: a persisted selection or an invalid repeat.
enum ComposeChoice {
    Selected(String),
    Invalid,
}

/// Derive the pending decisions from a collected diagnosis, gating each
/// prompt like the legacy snapshot flags.
pub(crate) fn pending_decisions(diagnosis: &mut DoctorDiagnosis) -> PendingDecisions {
    let questions = diagnosis.pending_questions();
    PendingDecisions {
        boot_candidates: questions.boot_candidates,
        e2e_candidates: questions.e2e_candidates,
        local_containers: questions.local_containers,
        health: questions.health,
        health_detected: questions.health_detected,
        suggested_health_url: questions.suggested_health_url,
        karate_profiles: questions.karate_profiles,
        karate_candidates: questions.karate_candidates,
        karate_profiles_value: questions.karate_profiles_value,
        karate_profiles_source: questions.karate_profiles_source,
        java_homes: questions.java_homes,
        java_details: questions.java_details,
        java_recommended: questions.java_recommended,
    }
}
