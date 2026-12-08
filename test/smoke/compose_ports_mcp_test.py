"""Doctor Configure compose_ports through real MCP stdio with real worktree writes."""
import json
import os
from pathlib import Path
import sys
import tempfile

from mcp_client import request

server = sys.argv[1]


def call(repo, name, error=False, **arguments):
    response = request(server, {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                               "params": {"name": name, "arguments": {"repo": str(repo), **arguments}}})
    result = response["result"]
    assert result["isError"] is error, response
    assert json.loads(result["content"][0]["text"]) == result["structuredContent"]
    return result["structuredContent"]


def configure(repo, doctor, answers, error=False):
    return call(repo, "doctor_configure", error=error,
                setupToken=doctor["interactive_setup"]["setupToken"], answers=answers)


QUESTION = {"BOOT_PORT": 8080, "KARATE_PORT": 8081}
BLOCK = "# BEGIN MAKEVN COMPOSE PORTS\nBOOT_PORT=8080\nKARATE_PORT=8081\n# END MAKEVN COMPOSE PORTS"

with tempfile.TemporaryDirectory(prefix="makevn-ports-") as directory:
    repo = Path(directory)
    (repo / "pom.xml").write_text(
        "<project><modelVersion>4.0.0</modelVersion><groupId>x</groupId>"
        "<artifactId>app</artifactId><version>1</version></project>")
    call(repo, "init")
    call(repo, "init", force=True)
    doctor = call(repo, "doctor")

    # Without any Compose stack the proposal cannot bind anything and is
    # rejected with the legacy message; the environment file never appears.
    failure = configure(repo, doctor, {"compose_ports": QUESTION}, error=True)
    assert (
        "not published by the selected Compose stacks"
        in failure["untrustedData"]["output"]
    ), failure
    assert not (repo / ".env").exists()

    # The exported-name guard fires before any stack resolution.
    os.environ["EXPORTED_PORT"] = "1"
    try:
        failure = configure(repo, doctor, {"compose_ports": {"EXPORTED_PORT": 8080}}, error=True)
        assert "exported" in failure["untrustedData"]["output"], failure
    finally:
        os.environ.pop("EXPORTED_PORT")


with tempfile.TemporaryDirectory(prefix="makevn-ports-unsupported-") as directory:
    repo = Path(directory)
    doctor = call(repo, "doctor")
    failure = configure(repo, doctor, {"compose_ports": {"BOOT_PORT": 8080}}, error=True)
    assert "No Maven project detected" in failure["untrustedData"]["output"], failure