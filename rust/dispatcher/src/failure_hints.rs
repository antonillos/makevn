pub(crate) struct FailureHint {
    pub(crate) code: &'static str,
    pub(crate) next: &'static str,
    pub(crate) stream: &'static str,
}

pub(crate) fn classify(output: &str) -> Option<FailureHint> {
    let output = output.to_ascii_lowercase();
    let (code, next, stream) = if output.starts_with("execution supervisor exited")
        || output.starts_with("invalid supervisor result")
    {
        (
            "SUPERVISOR_FAILED",
            "Inspect the supervisor stream and confirm the execution is terminal before retrying.",
            "supervisor",
        )
    } else if output.contains("[maven_offline_dependency]")
        || output.contains("in offline mode")
        || output.contains("offline/mirrored maven settings prevent")
    {
        (
            "MAVEN_OFFLINE_DEPENDENCY",
            "Populate the selected local repository in an authorized online Maven run or select a repository that already contains the required artifacts.",
            "maven",
        )
    } else if output.contains("[maven_local_repository_unavailable]")
        || output.contains("makevn maven repository")
    {
        (
            "MAVEN_LOCAL_REPOSITORY_UNAVAILABLE",
            "Check the selected worktree cache path and permissions before retrying.",
            "stderr",
        )
    } else if output.contains("[jdk_unavailable]")
        || output.contains("could not resolve code jdk")
        || output.contains("could not resolve karate jdk")
    {
        (
            "JDK_UNAVAILABLE",
            "Run MakeVN doctor in the same worktree and resolve its Java configuration diagnostic.",
            "stderr",
        )
    } else {
        return None;
    };
    Some(FailureHint { code, next, stream })
}
