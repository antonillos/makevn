use serde_json::json;

#[test]
fn configure_requires_a_token_and_nonempty_answers() {
    for invalid in [
        json!({}),
        json!({"setupToken": "", "answers": {"local_containers": false}}),
        json!({"setupToken": "current", "answers": {}}),
        json!({"setupToken": "current", "answers": []}),
    ] {
        assert!(super::validate_arguments(&invalid).is_err());
    }
    assert!(super::validate_arguments(
        &json!({"setupToken": "current", "answers": {"local_containers": false}})
    )
    .is_ok());
}

#[test]
fn doctor_exposes_questions_and_configure_in_the_mcp_contract() {
    let tools = crate::mcp_server::tools_list();
    let configure = tools
        .iter()
        .find(|tool| tool["name"] == "doctor_configure")
        .unwrap();
    assert_eq!(
        configure["inputSchema"]["properties"]["answers"],
        super::answers_schema()
    );
    assert_eq!(
        configure["inputSchema"]["properties"]["answers"]["properties"]["code_java_home"]["type"],
        "string"
    );
    assert_eq!(
        configure["inputSchema"]["properties"]["answers"]["properties"]["karate_app_profiles"]
            ["type"],
        "string"
    );
    assert!(
        configure["inputSchema"]["properties"]["answers"]["properties"]["karate_app_profiles"]
            ["description"]
            .as_str()
            .is_some_and(|description| description.contains("@auto"))
    );
    assert_eq!(
        configure["inputSchema"]["properties"]["answers"]["properties"]["compose_env_file"]["type"],
        "string"
    );
    assert_eq!(
        configure["outputSchema"]["properties"]["compose_env_file"]["type"],
        "string"
    );
    let ports = &configure["inputSchema"]["properties"]["answers"]["properties"]["compose_ports"];
    assert_eq!(ports["type"], "object");
    assert_eq!(ports["additionalProperties"]["minimum"], 1);
    assert_eq!(ports["additionalProperties"]["maximum"], 65535);
    assert_eq!(
        configure["outputSchema"]["properties"]["interactive_setup"],
        super::setup_schema()
    );
    assert!(!crate::mcp_execution::inspection("doctor_configure"));
}

#[test]
fn doctor_snapshot_survives_result_serialization() {
    let mut snapshot = json!({"interactive_setup": {"required": true, "status": "pending", "questions": [], "setupToken": "current"}, "suggested_next_step": {"next": "makevn init"}});
    snapshot["runtimeIdentity"] = crate::mcp_server::capabilities()["runtimeIdentity"].clone();
    snapshot["projectSkillCopies"] = json!([{"name": "makevn", "provenance": "modified"}]);
    let result = crate::mcp_server::ToolCallResult {
        output: "diagnostic".into(),
        exit_code: 0,
        duration_ms: 1,
        doctor_snapshot: Some(snapshot.clone()),
        next_suggestion: None,
        test_failures: None,
    };
    let restored = serde_json::from_value(serde_json::to_value(result).unwrap()).unwrap();
    let response = crate::mcp_server::standard_tool_result(&restored, &json!({"name": "doctor"}));
    assert_eq!(
        response["structuredContent"]["interactive_setup"],
        snapshot["interactive_setup"]
    );
    assert_eq!(
        response["structuredContent"]["suggested_next_step"],
        snapshot["suggested_next_step"]
    );
    for field in ["runtimeIdentity", "projectSkillCopies"] {
        assert_eq!(response["structuredContent"][field], snapshot[field]);
    }
}

#[test]
fn capabilities_exposes_the_identity_returned_by_the_server() {
    let capabilities = crate::mcp_server::capabilities();
    let result = crate::mcp_server::ToolCallResult {
        output: capabilities.to_string(),
        exit_code: 0,
        duration_ms: 0,
        doctor_snapshot: None,
        next_suggestion: None,
        test_failures: None,
    };
    let response =
        crate::mcp_server::standard_tool_result(&result, &json!({"name": "capabilities"}));
    let identity = &response["structuredContent"]["runtimeIdentity"];
    assert_eq!(identity, &capabilities["runtimeIdentity"]);
    assert_eq!(identity["version"], crate::makevn_version());
    assert_eq!(identity["capabilitiesVersion"], 1);
    assert!(identity.get("revision").is_some());
    assert!(identity.get("skillsFingerprint").is_some());
}

#[test]
fn stale_setup_response_requires_a_fresh_doctor_call() {
    let result = crate::mcp_server::ToolCallResult {
        output: "diagnostic".into(),
        exit_code: 2,
        duration_ms: 1,
        doctor_snapshot: Some(json!({
            "errorCode": super::STALE_SETUP_TOKEN,
            "repository_analysis": {"repo_root": "/repo/worktree"},
            "interactive_setup": {"required": true, "status": "pending", "questions": [], "setupToken": "obsolete"},
            "suggested_next_step": {"next": ""}
        })),
        next_suggestion: Some(super::STALE_SETUP_GUIDANCE.into()),
        test_failures: None,
    };
    let response =
        crate::mcp_server::standard_tool_result(&result, &json!({"name": "doctor_configure"}));
    assert_eq!(response["isError"], true);
    let structured = &response["structuredContent"];
    assert_eq!(structured["errorCode"], super::STALE_SETUP_TOKEN);
    assert!(structured["interactive_setup"]["setupToken"].is_null());
    assert_eq!(structured["suggested_next_step"]["tool"], "doctor");
    assert_eq!(
        structured["suggested_next_step"]["arguments"]["repo"],
        "/repo/worktree"
    );
    assert_eq!(structured["nextSuggestion"], super::STALE_SETUP_GUIDANCE);
}
