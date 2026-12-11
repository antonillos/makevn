"""Verify isolation against a Compose process and a real occupied host port."""

import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time
import unittest


ROOT = Path(__file__).resolve().parents[2]
DOCKER_CODE = ROOT / "libexec" / "makevn" / "docker"
RUNTIME = Path(os.environ.get(
    "MAKEVN_RUST_RUNTIME", ROOT / "rust" / "dispatcher" / "target" / "debug" / "makevn",
)).resolve()
LAUNCH = r'''
source "$1/../common/core.sh"
export MAKEVN_LIBEXEC_DIR="$1/.."
export MAKEVN_COMPOSE_PROJECT_SCOPE=worktree
exec 9>"$2"
makevn_load_isolated_ports "$3" "$3/compose.yml" prepare "" "$4" "" 9 || exit $?
printf '%s\n' "$POSTGRES_HOST_PORT" "$SPRING_DATASOURCE_URL" "$SERVER_PORT"
'''
COMPOSE = """#!/usr/bin/env python3
import json, os, sys
if "--services" in sys.argv:
    print("postgres")
elif "up" in sys.argv or "down" in sys.argv:
    print(f"Compose was given POSTGRES_HOST_PORT={os.environ['POSTGRES_HOST_PORT']}")
elif "ps" not in sys.argv:
    print(json.dumps({"services": {"postgres": {"ports": [
        {"published": os.environ["POSTGRES_HOST_PORT"], "target": 5432, "host_ip": "127.0.0.1"}
    ]}}}))
"""


class WorktreePortsTest(unittest.TestCase):
    def test_startup_lock_survives_the_planner_process(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            script = r'''
exec 9>"$1"
"$2" --makevn-worktree-ports load-locked "$5" "$5/compose.yml" 9
touch "$3"
[[ -z "$4" ]] || read -r release
'''
            command = ["bash", "-ec", script, "test", str(root / "lock"), str(RUNTIME)]
            first_marker, second_marker = root / "first", root / "second"
            with subprocess.Popen([*command, str(first_marker), "wait", str(root)], stdin=subprocess.PIPE, text=True) as first:
                try:
                    deadline = time.monotonic() + 5
                    while not first_marker.exists() and time.monotonic() < deadline:
                        time.sleep(0.01)
                    self.assertTrue(first_marker.exists())
                    with subprocess.Popen([*command, str(second_marker), "", str(root)]) as second:
                        with self.assertRaises(subprocess.TimeoutExpired):
                            second.wait(timeout=0.25)
                        self.assertFalse(second_marker.exists())
                        first.communicate("release\n", timeout=5)
                        self.assertEqual(second.wait(timeout=5), 0)
                    self.assertTrue(second_marker.exists())
                finally:
                    if first.poll() is None:
                        first.kill()

    def test_remaps_inherited_port_and_updates_clients(self):
        with tempfile.TemporaryDirectory() as directory, socket.socket() as occupied:
            root = Path(directory)
            occupied.bind(("127.0.0.1", 0))
            default = str(occupied.getsockname()[1])
            compose = root / "docker-compose"
            compose.write_text(COMPOSE)
            compose.chmod(0o700)
            docker = root / "docker"
            docker.write_text(
                "#!/bin/sh\n"
                "case \"$*\" in\n"
                "  'ps -q') exit 0;;\n"
                "  'context inspect '*) printf '%s\\n' 'unix:///isolated-test';;\n"
                "  *) exit 1;;\n"
                "esac\n"
            )
            docker.chmod(0o700)
            env = dict(os.environ, POSTGRES_HOST_PORT=default, DOCKER_HOST="unix:///isolated-test",
                       MAKEVN_RUST_RUNTIME=str(RUNTIME))
            env["PATH"] = f"{root}{os.pathsep}{env['PATH']}"
            env.pop("DOCKER_CONTEXT", None)
            for name in ("worktree-a", "worktree-b"):
                repo = root / name
                (repo / ".makevn").mkdir(parents=True)
                (repo / "pom.xml").write_text("<project/>")
                (repo / "compose.yml").write_text('ports: ["127.0.0.1:${POSTGRES_HOST_PORT}:5432"]\n')
                (repo / ".makevn/config").write_text(
                    f'MAKEVN_COMPOSE_PROJECT_SCOPE=worktree\nMAKEVN_COMPOSE_FILE="{repo / "compose.yml"}"\n'
                )
                (repo / ".makevn/worktree-clients.json").write_text(json.dumps({
                    "SPRING_DATASOURCE_URL": "jdbc:postgresql://127.0.0.1:${POSTGRES_HOST_PORT}/app",
                    "SERVER_PORT": "${MAKEVN_APP_HOST_PORT}",
                }))
                args = ["bash", "-c", LAUNCH, "test", str(DOCKER_CODE), str(root / "lock"),
                        str(repo), str(compose)]
                result = subprocess.run(args, env=env, capture_output=True, text=True)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                port, data_source, app_port = result.stdout.splitlines()
                self.assertNotEqual(port, default)
                self.assertNotEqual(app_port, port)
                self.assertEqual(data_source, f"jdbc:postgresql://127.0.0.1:{port}/app")
                loaded = subprocess.check_output(
                    [str(RUNTIME), "--makevn-worktree-ports", "load", str(repo), str(repo / "compose.yml")],
                    env=env, text=True,
                )
                assignments = dict(line.split("=", 1) for line in loaded.splitlines())
                self.assertEqual(assignments["POSTGRES_HOST_PORT"], port)
                self.assertEqual(assignments["SPRING_DATASOURCE_URL"], data_source)
                self.assertEqual(assignments["SERVER_PORT"], app_port)
                retry = subprocess.run(args, env=env, capture_output=True, text=True, check=True)
                self.assertEqual(retry.stdout, result.stdout)
                with socket.socket() as claimed:
                    claimed.bind(("127.0.0.1", int(port)))
                    recovered = subprocess.run(args, env=env, capture_output=True, text=True, check=True)
                    new_port, data_source, new_app_port = recovered.stdout.splitlines()
                    self.assertNotEqual(new_port, port)
                    self.assertEqual(new_app_port, app_port)
                    self.assertEqual(data_source, f"jdbc:postgresql://127.0.0.1:{new_port}/app")
                for action in ("docker-up", "docker-down"):
                    cli_env = {**env, "MAKEVN_INSTALL_ROOT": str(ROOT), "PYTHONDONTWRITEBYTECODE": "1"}
                    cli_env.pop("MAKEVN_RUST_RUNTIME")
                    lifecycle = subprocess.run(
                        [str(RUNTIME), "--repo", str(repo), action],
                        env=cli_env, capture_output=True,
                        text=True, timeout=15,
                    )
                    self.assertEqual(lifecycle.returncode, 0, lifecycle.stdout + lifecycle.stderr)
                    self.assertIn(f"Compose was given POSTGRES_HOST_PORT={new_port}", lifecycle.stdout)
                    if action == "docker-up":
                        prefix = "Compose worktree ports: "
                        report = next(line[len(prefix):] for line in lifecycle.stdout.splitlines()
                                      if line.startswith(prefix))
                        self.assertEqual(json.loads(report)["assigned"]["POSTGRES_HOST_PORT"], new_port)
            self.assertEqual(str(occupied.getsockname()[1]), default)

    def test_linked_checkout_defaults_to_worktree_and_honors_opt_out(self):
        with tempfile.TemporaryDirectory() as directory:
            repo = Path(directory)
            gitdir = repo / "worktrees" / "isolated"
            gitdir.mkdir(parents=True)
            (gitdir / "commondir").write_text("../..\n")
            (repo / ".git").write_text(f"gitdir: {gitdir}\n")
            args = [str(RUNTIME), "--makevn-compose-scope", str(repo)]
            env = dict(os.environ, MAKEVN_COMPOSE_PROJECT_SCOPE="")
            self.assertEqual(subprocess.check_output(args, env=env, text=True).strip(), "worktree")
            compose = repo / "compose.yml"
            compose.touch()
            scoped = subprocess.check_output([*args, str(compose)], env=env, text=True).splitlines()
            self.assertEqual(scoped[0], "-p")
            self.assertTrue(scoped[1].startswith("makevn-"))
            env["MAKEVN_COMPOSE_PROJECT_SCOPE"] = "compose"
            self.assertEqual(subprocess.check_output([*args, str(compose)], env=env, text=True), "")


if __name__ == "__main__":
    unittest.main()
