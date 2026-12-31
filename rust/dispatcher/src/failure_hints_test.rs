use super::classify;

#[test]
fn failure_hints_match_case_insensitively_in_priority_order() {
    for (message, code, stream) in [
        (
            "Invalid supervisor result: [JDK_UNAVAILABLE]",
            "SUPERVISOR_FAILED",
            "supervisor",
        ),
        (
            "Execution supervisor exited: in offline mode",
            "SUPERVISOR_FAILED",
            "supervisor",
        ),
        (
            "MAKEVN Maven repository unavailable in offline mode",
            "MAVEN_OFFLINE_DEPENDENCY",
            "maven",
        ),
        (
            "[MAVEN_OFFLINE_DEPENDENCY]",
            "MAVEN_OFFLINE_DEPENDENCY",
            "maven",
        ),
        (
            "Offline/mirrored Maven settings prevent execution",
            "MAVEN_OFFLINE_DEPENDENCY",
            "maven",
        ),
        (
            "MAKEVN Maven repository unavailable: could not resolve Code JDK",
            "MAVEN_LOCAL_REPOSITORY_UNAVAILABLE",
            "stderr",
        ),
        (
            "[MAVEN_LOCAL_REPOSITORY_UNAVAILABLE]",
            "MAVEN_LOCAL_REPOSITORY_UNAVAILABLE",
            "stderr",
        ),
        ("[JDK_UNAVAILABLE]", "JDK_UNAVAILABLE", "stderr"),
        ("could not resolve Code JDK", "JDK_UNAVAILABLE", "stderr"),
        ("could not resolve Karate JDK", "JDK_UNAVAILABLE", "stderr"),
    ] {
        let hint = classify(message).unwrap();
        assert_eq!((hint.code, hint.stream), (code, stream), "{message}");
    }
    assert!(classify("log mentions an invalid supervisor result").is_none());
}
