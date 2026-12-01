"""Exercise per-worktree Compose routing and the opt-in Kafka TCP gate."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[2]
RUNTIME = ROOT / "libexec/makevn"
sys.path.insert(0, str(RUNTIME / "common"))
from kafka_preflight import check, parse_endpoints


endpoints = parse_endpoints("localhost:19092, [::1]:29092")
assert endpoints == [("localhost", 19092), ("::1", 29092)]
with patch("socket.create_connection", side_effect=[OSError(), OSError()]) as connect:
    assert not check(endpoints)
    assert connect.call_count == 2
with patch("socket.create_connection") as connect:
    assert check(endpoints)
    connect.assert_called_once_with(("localhost", 19092), timeout=1)


with tempfile.TemporaryDirectory(prefix="makevn-compose-worktrees-") as directory:
    root = Path(directory)
    compose = root / "docker-compose"
    compose.write_text(
        "#!/bin/sh\n"
        'printf "%s\\n" "$@" >> "$PWD/compose-args"\n'
        'case "$*" in\n'
        '  *"config --services") echo mock;;\n'
        '  *"config --format json") cat "$PWD/compose-model.json";;\n'
        'esac\n'
    )
    compose.chmod(0o755)
    env = {**os.environ, "PATH": f"{root}:{os.environ['PATH']}"}
    env.pop("MAKEVN_COMPOSE_PROJECT_SCOPE", None)
    projects = []
    for name, port in [("first", 19092), ("second", 29092)]:
        repo = root / name
        (repo / ".makevn").mkdir(parents=True)
        (repo / "pom.xml").write_text("<project/>")
        (repo / "compose.yml").touch()
        (repo / "compose-model.json").write_text(json.dumps({
            "services": {"mock": {"ports": [{"published": str(port), "target": 9092}]}}
        }))
        (repo / ".makevn/config").write_text(
            f'MAKEVN_COMPOSE_FILE="{repo}/compose.yml"\nMAKEVN_COMPOSE_PROJECT_SCOPE=worktree\n'
        )
        def backend(*args):
            return subprocess.run(
                ["bash", str(RUNTIME / "backend.sh"), *args, "--repo", str(repo)],
                env=env, text=True, capture_output=True, timeout=30, check=True,
            ).stdout
        backend("docker-logs", "--json")
        flags = (repo / "compose-args").read_text().splitlines()
        project = flags[flags.index("-p") + 1]
        assert project.startswith("makevn-"), flags
        projects.append(project)
        doctor = json.loads(backend("doctor", "--format", "json"))
        assert doctor["compose_project_scope"] == "worktree", doctor
        summary = doctor["docker_bind_mounts"]["compose"]
        assert summary["project"] == project, summary
        assert summary["publishedPorts"][0]["port"] == port, summary
        with (repo / ".makevn/config").open("a") as config:
            config.write("MAKEVN_KAFKA_BOOTSTRAP_SERVERS=localhost:99999\n")
        for key, goal, status in [
            ("verify-changes", "package", 0),
            ("verify-changes", "verify", 2),
            ("pr-verify", "verify", 0),
        ]:
            preflight = subprocess.run(
                ["bash", "-c", 'source "$1"; makevn_kafka_preflight "$2" "$3" mvn "$4"',
                 "bash", str(RUNTIME / "common.sh"), str(repo), key, goal],
                env=env, text=True, capture_output=True, timeout=10,
            )
            assert preflight.returncode == status, preflight.stderr
    assert projects[0] != projects[1]
