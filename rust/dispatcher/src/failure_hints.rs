#[derive(Clone, Copy)]
pub(crate) struct FailureHint {
    pub(crate) code: &'static str,
    pub(crate) next: &'static str,
    pub(crate) stream: &'static str,
}

const SUPERVISOR_PREFIXES: &[&str] = &["execution supervisor exited", "invalid supervisor result"];

const SUPERVISOR_HINT: FailureHint = FailureHint {
    code: "SUPERVISOR_FAILED",
    next: "Inspect the supervisor stream and confirm the execution is terminal before retrying.",
    stream: "supervisor",
};

const FAILURE_HINTS: &[(&[&str], FailureHint)] = &[
    (
        &[
            "[maven_offline_dependency]",
            "in offline mode",
            "offline/mirrored maven settings prevent",
        ],
        FailureHint {
            code: "MAVEN_OFFLINE_DEPENDENCY",
            next: "Populate the selected local repository in an authorized online Maven run or select a repository that already contains the required artifacts.",
            stream: "maven",
        },
    ),
    (
        &[
            "[maven_local_repository_unavailable]",
            "makevn maven repository",
        ],
        FailureHint {
            code: "MAVEN_LOCAL_REPOSITORY_UNAVAILABLE",
            next: "Check the selected worktree cache path and permissions before retrying.",
            stream: "stderr",
        },
    ),
    (
        &[
            "[jdk_unavailable]",
            "could not resolve code jdk",
            "could not resolve karate jdk",
        ],
        FailureHint {
            code: "JDK_UNAVAILABLE",
            next: "Run MakeVN doctor in the same worktree and resolve its Java configuration diagnostic.",
            stream: "stderr",
        },
    ),
];

pub(crate) fn classify(output: &str) -> Option<FailureHint> {
    let output = output.to_ascii_lowercase();
    if SUPERVISOR_PREFIXES
        .iter()
        .any(|&prefix| output.starts_with(prefix))
    {
        return Some(SUPERVISOR_HINT);
    }
    FAILURE_HINTS
        .iter()
        .find(|(patterns, _)| patterns.iter().any(|&pattern| output.contains(pattern)))
        .map(|(_, hint)| *hint)
}

#[cfg(test)]
#[path = "failure_hints_test.rs"]
mod tests;
