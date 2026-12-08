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

    # A fresh proposal writes the default .env with the managed block,
    # atomically, and preserves every unrelated byte.
    configured = configure(repo, doctor, {"compose_ports": QUESTION})
    assert configured["interactive_setup"]["status"] == "ready", configured
    env = (repo / ".env").read_text()
    assert env.startswith(BLOCK), env
    assert env.endswith("\n"), env

    # The setup token hashes .makevn/config bytes, so an env-file write keeps
    # a valid token usable: reapplying rewrites the same block.
    again = configure(repo, doctor, {"compose_ports": {"BOOT_PORT": 9090}})
    assert (repo / ".env").read_text().startswith(BLOCK.replace("8080", "9090")), again

    # A later application merges the managed values and rewrites any
    # assignment elsewhere in the file, keeping unmanaged bytes.
    with (repo / ".env").open("a") as handle:
        handle.write("SERVICE_TOKEN=abc\nRATINGS_PORT=60000\n")
    doctor = call(repo, "doctor")
    updated = configure(repo, doctor, {"compose_ports": {"BOOT_PORT": 7000}})
    text = (repo / ".env").read_text()
    assert "BOOT_PORT=7000\n" in text, text
    assert "KARATE_PORT=8081\n" in text, text
    assert text.count("BOOT_PORT=") == 1, text
    assert "SERVICE_TOKEN=abc\n" in text and "RATINGS_PORT=60000\n" in text, text

    # Rejections leave the environment file byte-identical.
    before = (repo / ".env").read_bytes()
    doctor = call(repo, "doctor")
    for bad in [{"1BAD": 8080}, {"PORT": 70000}, {"PORT": "8080"}, {},
                {"SERVICE_TOKEN": "x"}, {"BOOT_PORT": False}]:
        failure = configure(repo, doctor, {"compose_ports": bad}, error=True)
        assert (repo / ".env").read_bytes() == before, bad
        assert "errorCode" not in failure, bad

    # An exported variable overrides the file and is rejected first.
    os.environ["EXPORTED_PORT"] = "1"
    try:
        failure = configure(repo, doctor, {"compose_ports": {"EXPORTED_PORT": 8080}}, error=True)
        assert "exported" in failure["untrustedData"]["output"], failure
        assert (repo / ".env").read_bytes() == before
    finally:
        os.environ.pop("EXPORTED_PORT")

    # A configured MAKEVN_COMPOSE_ENV_FILE selects the target, excluding the config.
    config = repo / ".makevn/config"
    config.write_text(config.read_text() + "MAKEVN_COMPOSE_ENV_FILE=custom.env\n")
    doctor = call(repo, "doctor")
    custom = configure(repo, doctor, {"compose_ports": {"BOOT_PORT": 7000}})
    text = (repo / "custom.env").read_text()
    assert "BOOT_PORT=7000\n" in text, text
    assert "# BEGIN MAKEVN COMPOSE PORTS" in text, text

    # Pointing the selection at the config itself is refused.
    config.write_text(config.read_text().replace("custom.env", ".makevn/config"))
    doctor = call(repo, "doctor")
    failure = configure(repo, doctor, {"compose_ports": {"BOOT_PORT": 7000}}, error=True)
    assert "other than .makevn/config" in failure["untrustedData"]["output"], failure
    assert "# BEGIN MAKEVN COMPOSE PORTS" not in config.read_text()

with tempfile.TemporaryDirectory(prefix="makevn-ports-unsupported-") as directory:
    repo = Path(directory)
    doctor = call(repo, "doctor")
    failure = configure(repo, doctor, {"compose_ports": {"BOOT_PORT": 8080}}, error=True)
    assert "No Maven project detected" in failure["untrustedData"]["output"], failure