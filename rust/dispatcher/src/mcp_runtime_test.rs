use super::*;

#[test]
fn claim_policy_covers_verification_variants_in_direct_calls_and_workflows() {
    let path = "/trusted/adapter";
    for tool in [
        "test",
        "verify",
        "verify_ut",
        "verify_ut_coverage",
        "verify_it",
        "verify_it_coverage",
        "verify_changes",
    ] {
        let mut direct = json!({"name": tool, "arguments": {}});
        assert_eq!(
            super::claim_adapter(&mut direct, Some(path.into())).unwrap(),
            Some(PathBuf::from(path))
        );
        for workflow in ["composite_run", "parallel_run"] {
            let mut call = json!({"name": workflow, "arguments": {"steps": [{"tool": tool}]}});
            assert!(super::claim_adapter(&mut call, Some(path.into())).is_err());
            assert!(super::claim_adapter(&mut call, None).unwrap().is_none());
        }
    }
}

#[test]
fn replacing_the_executable_warns_existing_sessions_and_preserves_guidance() {
    let dir = std::env::temp_dir().join(crate::mcp_execution::new_id().unwrap());
    std::fs::create_dir(&dir).unwrap();
    let executable = dir.join("makevn-mcp");
    let replacement = dir.join("replacement");
    std::fs::write(&executable, "original").unwrap();
    let original = executable_revision(&executable);
    let params = json!({"name": "doctor"});
    let unchanged = mcp_server::tool_failure_response(json!(1), &params, "example error".into());
    let mut response = unchanged.clone();

    add_stale_session_warning(&mut response, original, &executable);
    assert_eq!(response, unchanged);

    std::fs::write(&replacement, "replacement").unwrap();
    std::fs::rename(&replacement, &executable).unwrap();
    add_stale_session_warning(&mut response, original, &executable);
    let mut current_session = unchanged.clone();
    add_stale_session_warning(
        &mut current_session,
        executable_revision(&executable),
        &executable,
    );
    let mut rpc_error = json!({"id": 2, "error": {"code": -32602, "message": "invalid params"}});
    let unchanged_error = rpc_error.clone();
    add_stale_session_warning(&mut rpc_error, original, &executable);
    std::fs::remove_dir_all(&dir).unwrap();

    let result = &response["result"];
    let data = &result["structuredContent"];
    let next = data["nextSuggestion"].as_str().unwrap();
    assert!(next.contains(env!("CARGO_PKG_VERSION")));
    assert!(next.contains("Reconnect the MakeVN MCP server after active executions finish"));
    let previous = unchanged["result"]["structuredContent"]["nextSuggestion"]
        .as_str()
        .unwrap();
    assert!(next.ends_with(previous));
    assert_eq!(result["isError"], true);
    let mirrored: Value =
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(&mirrored, data);
    assert_eq!(current_session, unchanged);
    assert_eq!(rpc_error, unchanged_error);
}

#[test]
fn missing_backend_falls_back_to_maven_directly_and_in_workflows() {
    let cwd = std::env::current_dir().unwrap();
    let repo = effective_repo(&Value::Null, cwd.to_str()).unwrap();
    let expected = BTreeSet::new();
    let backend = Path::new("/unused/makevn");
    let mut direct = json!({"name":"format","arguments":{"apply":true,"mvnd":true}});
    assert_eq!(
        daemon_worktrees(&mut direct, &repo, backend).unwrap(),
        expected
    );
    assert_eq!(direct["arguments"]["mvnd"], false);
    direct["arguments"]["mvnd"] = json!(false);
    assert!(daemon_worktrees(&mut direct, &repo, backend)
        .unwrap()
        .is_empty());

    let mut workflow = json!({"name":"composite_run","arguments":{"steps":[
        {"tool":"format","arguments":{"mvnd":true}},
        {"tool":"test","arguments":{"mvnd":true,"name":"ExampleTest"}}
    ]}});
    assert_eq!(
        daemon_worktrees(&mut workflow, &repo, backend).unwrap(),
        expected
    );
    for step in workflow["arguments"]["steps"].as_array().unwrap() {
        assert_eq!(step["arguments"]["mvnd"], false);
    }

    workflow["name"] = json!("parallel_run");
    workflow["arguments"]["steps"][0]["arguments"]["mvnd"] = json!(true);
    let error = daemon_worktrees(&mut workflow, &repo, backend).unwrap_err();
    assert!(error.contains("Maven Daemon format shares worktree"));
}

#[test]
fn cancellation_preserves_tool_guidance_and_mirrors_the_final_result() {
    for tool in [
        "docker_up",
        "docker_down",
        "docker_ps",
        "docker_stats",
        "docker_ps_required",
        "karate_docker_up",
        "karate_docker_down",
        "karate_all",
    ] {
        let result = ToolCallResult {
            output: "startup interrupted".into(),
            exit_code: -1,
            duration_ms: 1,
            doctor_snapshot: None,
            next_suggestion: None,
            test_failures: None,
        };
        let mut response = mcp_server::standard_tool_result(&result, &json!({"name": tool}));
        let original = response["structuredContent"]["nextSuggestion"]
            .as_str()
            .unwrap()
            .to_owned();
        let record: ExecutionRecord = serde_json::from_value(json!({
            "executionId": "execution", "sessionId": "session", "command": tool,
            "repo": "/repo", "pr": null, "repositories": ["/repo"], "pullRequests": [],
            "startedAtMs": 0, "durationMs": 1, "state": "cancelled",
            "logPaths": ["supervisor.log"], "exitCode": -1, "currentPhase": null
        }))
        .unwrap();

        add_identity(&mut response, &record);

        let data = &response["structuredContent"];
        let guidance = data["nextSuggestion"].as_str().unwrap();
        assert!(guidance.starts_with("Execution cancelled; inspect its preserved logs"));
        assert!(guidance.ends_with(&original));
        assert!(guidance.contains("Use MakeVN exclusively"));
        assert_eq!(data["executionState"], "cancelled");
        assert_eq!(data["logPaths"], json!(["supervisor.log"]));
        assert_eq!(data["exitCode"], -1);
        assert_eq!(response["isError"], true);
        let mirrored: Value =
            serde_json::from_str(response["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(&mirrored, data);
    }
}

#[test]
fn cleanup_tool_exposes_options_and_structured_counts() {
    let tools = control_tools();
    let tool = tools
        .iter()
        .find(|tool| tool["name"] == "execution_cleanup")
        .unwrap();
    assert!(!control_name("execution_cleanup"));
    assert_eq!(
        tool["inputSchema"]["properties"]["dryRun"]["type"],
        "boolean"
    );
    assert_eq!(
        tool["outputSchema"]["properties"]["cleanup"]["properties"]["logsDeleted"]["type"],
        "integer"
    );
    assert!(validate_control_arguments(
        &json!({"name":"execution_cleanup","arguments":{"retentionDays":7,"dryRun":true}})
    )
    .is_ok());
    assert!(validate_control_arguments(
        &json!({"name":"execution_cleanup","arguments":{"dryRun":"yes"}})
    )
    .is_err());
    assert!(validate_control_arguments(
        &json!({"name":"execution_cleanup","arguments":{"unknown":true}})
    )
    .is_err());
}

#[test]
fn failed_execution_suggests_the_registered_log_query_and_preserves_guidance() {
    let id = "0123456789abcdef0123456789abcdef";
    let params = json!({"name":"execution_logs","arguments":{"executionId":id,"tail":40,"contains":"ERROR"}});
    assert!(control_name("execution_logs"));
    assert!(validate_control_arguments(&params).is_ok());
    let tool = control_tools()
        .into_iter()
        .find(|tool| tool["name"] == "execution_logs")
        .unwrap();
    assert_eq!(
        tool["outputSchema"]["properties"]["untrustedData"]["properties"]["executionLogs"]["type"],
        "object"
    );

    let record: ExecutionRecord = serde_json::from_value(json!({
        "executionId":id, "sessionId":"session", "command":"compile", "repo":"/repo",
        "repositories":["/repo"], "pullRequests":[], "startedAtMs":0, "durationMs":1,
        "state":"failed", "logPaths":[], "exitCode":1
    }))
    .unwrap();
    let mut result = json!({"structuredContent":{"nextSuggestion":"Check the compiler error."}});
    suggest_execution_logs(&mut result, &record);
    let guidance = result["structuredContent"]["nextSuggestion"]
        .as_str()
        .unwrap();
    assert!(guidance.contains(&format!(
        "execution_logs {}",
        json!({"executionId":id, "stream":"maven"})
    )));
    assert!(guidance.starts_with("Check the compiler error."));

    let mut result = json!({"structuredContent":{
        "nextSuggestion":"Check the supervisor.",
        "diagnosticStream":"supervisor"
    }});
    suggest_execution_logs(&mut result, &record);
    let guidance = result["structuredContent"]["nextSuggestion"]
        .as_str()
        .unwrap();
    assert!(guidance.contains(&format!(
        "execution_logs {}",
        json!({"executionId":id, "stream":"supervisor"})
    )));
    assert!(guidance.contains(&format!("execution-logs {id} --stream supervisor")));
}
