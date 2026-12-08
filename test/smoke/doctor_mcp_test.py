"""Exercise explicit init recommendations through the real MCP response."""
import json
import os
from pathlib import Path
import sys
import tempfile

from mcp_client import request as mcp_request

mcp = sys.argv[1]
# Keep the JDK candidates machine-neutral: an empty candidate list.
os.environ["MAKEVN_JDK_CANDIDATE_BASES"] = "/makevn-doctor-mcp-no-jdks"
os.environ["JAVA_HOME"] = ""
with tempfile.TemporaryDirectory() as tmp:
    repo = Path(tmp)
    (repo / "pom.xml").write_text(
        "<project><modelVersion>4.0.0</modelVersion><groupId>x</groupId>"
        "<artifactId>x</artifactId><version>1</version></project>\n"
    )

    def call(tool, _data=False, _error=False, **arguments):
        request = {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                   "params": {"name": tool, "arguments": {"repo": tmp, **arguments}}}
        result = mcp_request(mcp, request)["result"]
        data = result["structuredContent"]
        output = data["untrustedData"]["output"]
        if tool == "doctor":
            if "interactive setup required:" in output:
                assert "doctor_configure" in data["nextSuggestion"]
                assert data["interactive_setup"]["questions"]
                assert "configuration is pending" in data["message"]
                assert "Setup status: pending" in output
                assert "stdin_not_tty" in output
                assert "Suggestions require confirmation" in data["nextSuggestion"]
            elif "force: false" in output:
                assert data["nextSuggestion"] == "Run makevn init (MCP: init with force: false) before verification."
            elif "force: true" in output:
                assert "init with force: true" in data["nextSuggestion"]
            elif "Repository support status: unsupported" in output:
                assert "do not run init" in data["nextSuggestion"]
            else:
                assert "without running init" in data["nextSuggestion"]
        assert json.loads(result["content"][0]["text"]) == result["structuredContent"]
        assert result["isError"] is _error, result
        assert "\x1b" not in output, output
        assert "Working for" not in output, output
        if tool == "doctor" and not _data:
            for workflow_tool in ["composite_run", "parallel_run"]:
                pending = data["interactive_setup"]["required"]
                workflow = call(workflow_tool, _data=True,
                                _error=pending and workflow_tool == "composite_run",
                                steps=[{"tool": "doctor"}])
                step = workflow["untrustedData"]["workflow"]["steps"][0]
                assert step["nextSuggestion"] == data["nextSuggestion"], step
                assert step["exitCode"] == data["exitCode"]
        return data if _data else output

    assert "Init recommendation: makevn_init (force: false)" in call("doctor")
    call("init")
    assert "Init recommendation: none (already up to date)" in call("doctor")
    manifest = repo / ".makevn/manifest"
    manifest.write_text("\n".join(
        "makevn_version=old" if line.startswith("makevn_version=") else line
        for line in manifest.read_text().splitlines()) + "\n")
    assert "Init recommendation: makevn_init (force: true)" in call("doctor")
    call("init", force=True)
    (repo / ".makevn/state.json").unlink()
    assert "Init recommendation: makevn_init (force: true)" in call("doctor")
    for candidate in ["a", "b"]:
        compose = repo / candidate / "docker-compose.yml"
        compose.parent.mkdir()
        compose.write_text("services: {}\n")
    assert "interactive setup required:" in call("doctor")
with tempfile.TemporaryDirectory() as tmp:
    assert "Repository support status: unsupported" in call("doctor")
print("Doctor MCP recommendation tests passed")
