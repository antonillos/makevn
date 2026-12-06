"""Exercise volume-preserving startup and scoped resets through CLI and MCP."""
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import unittest

from mcp_client import request

ROOT = Path(__file__).resolve().parents[2]
CLI = str(Path(sys.argv[1]).resolve()) if len(sys.argv) > 1 else str(ROOT / "bin/makevn")
MCP = str(Path(sys.argv[2]).resolve()) if len(sys.argv) > 2 else None

FAKE_DOCKER = r'''import json
import os
from pathlib import Path
import sys

args = sys.argv[1:]
repo = Path(os.environ["MAKEVN_TEST_REPO"])
if Path(sys.argv[0]).name == "docker":
    if args[:2] == ["compose", "version"]:
        sys.exit(0)
    if args[:2] == ["context", "inspect"]:
        print("unix:///fixture.sock")
        sys.exit(0)
    occupied = os.environ.get("MAKEVN_TEST_DOCKER_PORT")
    if occupied and args[:2] == ["ps", "-q"]:
        print("123456789abc")
        sys.exit(0)
    if occupied and args[:1] == ["inspect"]:
        print(json.dumps([{
            "Id": "123456789abcdef0", "Name": "/other-kafka",
            "Config": {"Labels": {"com.docker.compose.project": "other-stack",
                                  "com.docker.compose.service": "kafka",
                                  "com.docker.compose.project.working_dir": str(repo / "other-worktree" / "compose")}},
            "NetworkSettings": {"Ports": {"9092/tcp": [{"HostPort": occupied, "HostIp": "0.0.0.0"}]}},
        }]))
        sys.exit(0)
    if args[:1] != ["compose"]:
        with (repo / "engine.jsonl").open("a") as stream:
            stream.write(json.dumps(args) + "\n")
        sys.exit(0)
    args = args[1:]
with (repo / "compose.jsonl").open("a") as stream:
    stream.write(json.dumps(args) + "\n")
if "config" in args:
    if "--services" in args:
        print("db")
        sys.exit(0)
    definition = {"image": "fixture"}
    compose_file = Path(args[args.index("-f") + 1])
    env_file = Path(args[args.index("--env-file") + 1]) if "--env-file" in args else compose_file.with_name(".env")
    if env_file.is_file():
        ports = [line.split("=", 1)[1] for line in env_file.read_text().splitlines() if line.startswith("KAFKA_PORT=")]
        if ports:
            definition["ports"] = [{"published": ports[-1], "target": 9092, "protocol": "tcp",
                                    "host_ip": "127.0.0.1" if env_file.name.startswith(".makevn-ports-") else None}]
    print(json.dumps({"services": {"db": definition}}))
    sys.exit(0)
action = next((item for item in args if item in ("up", "down")), None)
if action is None:
    sys.exit(0)
if action == os.environ.get("MAKEVN_TEST_FAIL_ACTION"):
    print("simulated compose failure", file=sys.stderr)
    sys.exit(23)
kind = "karate" if "/e2e/karate/" in args[args.index("-f") + 1] else "boot"
volume = repo / (kind + ".data")
if action == "down" and "-v" in args:
    volume.unlink(missing_ok=True)
if action == "up" and not volume.exists():
    volume.write_text("fresh")
'''


class DockerLifecycleTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix="makevn-lifecycle-")
        self.addCleanup(self.temporary.cleanup)
        self.repo = Path(self.temporary.name)
        self.bin = self.repo / "fake-bin"
        self.bin.mkdir()
        for name in ("docker", "docker-compose"):
            binary = self.bin / name
            binary.write_text(f"#!{sys.executable}\n" + FAKE_DOCKER)
            binary.chmod(0o755)
        (self.bin / "python3").symlink_to(sys.executable)
        self.env = {**os.environ, "PATH": f"{self.bin}:/usr/bin:/bin:/usr/sbin:/sbin",
                    "MAKEVN_TEST_REPO": str(self.repo), "MAKEVN_INSTALL_ROOT": str(ROOT),
                    "PYTHONDONTWRITEBYTECODE": "1"}
        for variable in ("PROFILE", "MAKEVN_TEST_FAIL_ACTION", "MAKEVN_COMPOSE_FILE",
                         "MAKEVN_E2E_COMPOSE_FILE", "DOCKER_HOST", "DOCKER_CONTEXT",
                         "KAFKA_PORT", "MAKEVN_TEST_DOCKER_PORT"):
            self.env.pop(variable, None)
        (self.repo / "pom.xml").write_text(
            "<project><modelVersion>4.0.0</modelVersion><groupId>x</groupId>"
            "<artifactId>app</artifactId><version>1</version></project>")
        for folder in ("code/boot/src/test/resources/compose", "e2e/karate/src/test/resources/compose"):
            compose = self.repo / folder
            compose.mkdir(parents=True)
            (compose / "docker-compose.yml").write_text("services:\n  db:\n    image: fixture\n")
            (compose / "docker-compose.override.yml").write_text("services:\n  db:\n    environment:\n      TEST: yes\n")
        self.cli("doctor", "--compact")
        self.cli("init")
        self.seed_volumes()
        self.clear_logs()

    def cli(self, command, *arguments, success=True):
        result = subprocess.run([CLI, "--repo", str(self.repo), command, *arguments],
                                env=self.env, capture_output=True, text=True)
        self.assertEqual(result.returncode == 0, success, result.stdout + result.stderr)
        return result

    def doctor_snapshot(self):
        result = subprocess.run(
            ["bash", str(ROOT / "libexec/makevn/backend.sh"), "doctor",
             "--format", "json", "--repo", str(self.repo)],
            env=self.env, capture_output=True, text=True, check=True,
        )
        return json.loads(result.stdout)

    def mcp(self, command, success=True, **arguments):
        from unittest.mock import patch
        with patch.dict(os.environ, self.env, clear=True):
            result = request(MCP, {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                                   "params": {"name": command.replace("-", "_"),
                                              "arguments": {"repo": str(self.repo), **arguments}}})["result"]
        self.assertEqual(result["isError"], not success, result)
        return result["structuredContent"]

    def seed_volumes(self):
        for kind in ("boot", "karate", "unrelated"):
            (self.repo / f"{kind}.data").write_text(f"saved-{kind}")

    def clear_logs(self):
        for name in ("compose.jsonl", "engine.jsonl"):
            (self.repo / name).write_text("")

    def records(self):
        return [json.loads(line) for line in (self.repo / "compose.jsonl").read_text().splitlines()]

    def test_up_and_down_preserve_all_volumes(self):
        for interface in ([self.cli, self.mcp] if MCP else [self.cli]):
            for prefix in ("docker", "karate-docker"):
                with self.subTest(interface=interface.__name__, prefix=prefix):
                    self.clear_logs()
                    interface(prefix + "-up")
                    interface(prefix + "-up")
                    interface(prefix + "-down")
                    lifecycle = [args for args in self.records() if "up" in args or "down" in args]
                    self.assertEqual([args[-2:] for args in lifecycle[:2]],
                                     [["up", "--detach"], ["up", "--detach"]])
                    self.assertEqual(len(lifecycle), 3)
                    self.assertEqual(lifecycle[-1][-1], "down")
                    self.assertNotIn("-v", lifecycle[-1])
                    for kind in ("boot", "karate", "unrelated"):
                        self.assertEqual((self.repo / f"{kind}.data").read_text(), f"saved-{kind}")
                    self.assertEqual((self.repo / "engine.jsonl").read_text(), "")

    def test_reset_deletes_only_selected_project_data(self):
        for interface in ([self.cli, self.mcp] if MCP else [self.cli]):
            for kind, prefix in (("boot", "docker"), ("karate", "karate-docker")):
                with self.subTest(interface=interface.__name__, kind=kind):
                    self.seed_volumes()
                    self.clear_logs()
                    interface(prefix + "-reset")
                    lifecycle = [args for args in self.records() if "up" in args or "down" in args]
                    self.assertEqual(len(lifecycle), 2)
                    self.assertEqual(lifecycle[0][-3:], ["down", "-v", "--remove-orphans"])
                    self.assertEqual(lifecycle[1][-2:], ["up", "--detach"])
                    self.assertEqual(lifecycle[0][:-3], lifecycle[1][:-2])
                    self.assertEqual(lifecycle[0].count("-f"), 2)
                    for volume in ("boot", "karate", "unrelated"):
                        expected = "fresh" if volume == kind else f"saved-{volume}"
                        self.assertEqual((self.repo / f"{volume}.data").read_text(), expected)
                    self.assertEqual((self.repo / "engine.jsonl").read_text(), "")

    def test_failed_reset_teardown_never_starts_services(self):
        self.env["MAKEVN_TEST_FAIL_ACTION"] = "down"
        for interface in ([self.cli, self.mcp] if MCP else [self.cli]):
            for prefix in ("docker", "karate-docker"):
                self.clear_logs()
                interface(prefix + "-reset", success=False)
                lifecycle = [args for args in self.records() if "down" in args or "up" in args]
                self.assertEqual(len(lifecycle), 1)
                self.assertEqual(lifecycle[0][-3:], ["down", "-v", "--remove-orphans"])
                self.assertEqual((self.repo / "boot.data").read_text(), "saved-boot")
                self.assertEqual((self.repo / "karate.data").read_text(), "saved-karate")

    def test_start_failure_is_reported_and_preserves_data(self):
        self.env["MAKEVN_TEST_FAIL_ACTION"] = "up"
        for prefix in ("docker", "karate-docker"):
            self.clear_logs()
            self.cli(prefix + "-up", success=False)
            lifecycle = [args for args in self.records() if "down" in args or "up" in args]
            self.assertEqual(len(lifecycle), 1)
            self.assertEqual(lifecycle[0][-2:], ["up", "--detach"])
        self.assertEqual((self.repo / "boot.data").read_text(), "saved-boot")
        self.assertEqual((self.repo / "karate.data").read_text(), "saved-karate")

    def test_compose_v2_and_karate_profile_are_preserved(self):
        (self.bin / "docker-compose").unlink()
        self.env["PROFILE"] = "local"
        for action in ("up", "down", "reset"):
            self.clear_logs()
            self.cli("karate-docker-" + action)
            for arguments in self.records():
                self.assertEqual(arguments[arguments.index("--profile") + 1], "local")
            self.assertEqual((self.repo / "engine.jsonl").read_text(), "")

    def test_shared_env_file_applies_to_both_stacks_and_diagnostics(self):
        for port, stack in zip((31010, 41010), sorted(self.repo.rglob("docker-compose.yml"))):
            stack.with_name(".env").write_text(f"KAFKA_PORT={port}\n")

        doctor = self.doctor_snapshot()
        fields = ("docker_bind_mounts", "docker_e2e_compose")
        local_ports = [doctor[field]["compose"]["publishedPorts"][0]["port"] for field in fields]
        self.assertEqual(local_ports, [31010, 41010])
        self.assertTrue(all("--env-file" not in args for args in self.records()))

        env_file = self.repo / "worktree ports.env"
        env_file.write_text("KAFKA_PORT=61010\n")
        configured = self.cli("doctor", "--compose-env-file", env_file.name, "--compact")
        self.assertIn(env_file.name, configured.stdout)
        self.assertIn("Boot Compose published ports: db *:61010/tcp", configured.stdout)
        self.assertIn("Karate Compose published ports: db *:61010/tcp", configured.stdout)
        self.assertEqual(env_file.read_text(), "KAFKA_PORT=61010\n")

        self.clear_logs()
        doctor = self.doctor_snapshot()
        self.assertEqual(doctor["compose_env_file"], env_file.name)
        for field in fields:
            self.assertEqual(doctor[field]["compose"]["publishedPorts"][0]["port"], 61010)
        for kind, prefix in (("boot", "docker"), ("karate", "karate-docker")):
            for interface in ([self.cli, self.mcp] if MCP else [self.cli]):
                interface(prefix + "-up")
                interface(prefix + "-down")
            self.cli("docker-logs", "--compose", kind, "--json")
            # The fixture has no running containers, so readiness must fail.
            self.cli("docker-ps-required", "--compose", kind, success=False)
        # Exercise the scoped diagnostics, including with the source-tree CLI shim.
        self.env["MAKEVN_EXECUTION_COMPOSE_FILE"] = str(next(self.repo.rglob("docker-compose.yml")))
        self.assertNotIn("Scope: Docker engine", self.cli("docker-ps").stdout)
        self.assertIn("No running containers for the selected Compose file", self.cli("docker-stats").stdout)

        records = self.records()
        self.assertTrue(records)
        for args in records:
            selected_env = Path(args[args.index("--env-file") + 1])
            self.assertTrue(selected_env.is_absolute(), args)
            self.assertEqual(selected_env.resolve(), env_file.resolve(), args)

    def test_doctor_configures_and_clears_the_shared_env_file(self):
        env_file = self.repo / "worktree.env"
        env_file.write_text("KAFKA_PORT=61010\n")
        config = self.repo / ".makevn/config"
        before = config.read_bytes()
        failed = self.cli("doctor", "--compose-env-file", "missing.env", success=False)
        self.assertIn("must be an existing file", failed.stdout + failed.stderr)
        self.assertEqual(config.read_bytes(), before)
        if MCP:
            initial = self.mcp("doctor")
            configured = self.mcp("doctor-configure", setupToken=initial["interactive_setup"]["setupToken"],
                                  answers={"compose_env_file": env_file.name})
            self.assertEqual(configured["compose_env_file"], env_file.name)
            self.assertEqual(configured["docker_e2e_compose"]["compose"]["publishedPorts"][0]["port"], 61010)
        else:
            self.cli("doctor", "--compose-env-file", str(env_file))
        self.cli("doctor", "--compose-env-file", "")
        self.assertEqual(self.doctor_snapshot()["compose_env_file"], "")
        self.assertEqual(env_file.read_text(), "KAFKA_PORT=61010\n")

    def test_port_proposal_rejects_busy_port_then_saves_without_touching_other_values(self):
        env_file = self.repo / ".env"
        previous = b"OTHER=keep\n"
        env_file.write_bytes(previous)
        config = self.repo / ".makevn/config"
        config_before = config.read_bytes()
        other_worktree = self.repo / "other-worktree"
        (other_worktree / "compose").mkdir(parents=True)
        (other_worktree / ".git").touch()
        self.env["MAKEVN_TEST_DOCKER_PORT"] = "65432"
        docker_proposal = {"KAFKA_PORT": 65432}
        if MCP:
            initial = self.mcp("doctor")
            blocked = self.mcp("doctor-configure", success=False, setupToken=initial["interactive_setup"]["setupToken"],
                               answers={"compose_ports": docker_proposal})
            report = blocked["untrustedData"]["composePortResult"]
            self.assertEqual(report["status"], "rejected")
            conflict, = report["conflicts"]
            self.assertEqual((conflict["port"], conflict["protocol"]), (65432, "tcp"))
            self.assertEqual((conflict["source"], conflict["project"], conflict["ownerService"]),
                             ("docker", "other-stack", "kafka"))
            self.assertEqual(Path(conflict["worktree"]).resolve(), other_worktree.resolve())
        else:
            failed = self.cli("doctor", "--compose-ports", json.dumps(docker_proposal), success=False)
            self.assertIn("container other-kafka", failed.stdout + failed.stderr)
            self.assertIn("other-worktree", failed.stdout + failed.stderr)
        self.assertEqual(env_file.read_bytes(), previous)
        self.assertEqual(config.read_bytes(), config_before)
        del self.env["MAKEVN_TEST_DOCKER_PORT"]
        with socket.socket() as busy:
            busy.bind(("127.0.0.1", 0))
            busy.listen()
            port = busy.getsockname()[1]
            proposal = {"KAFKA_PORT": port}
            failed = self.cli("doctor", "--compose-ports", json.dumps(proposal), success=False)
            self.assertIn(f"TCP port {port} is unavailable", failed.stdout + failed.stderr)
        self.assertEqual(env_file.read_bytes(), previous)
        self.assertEqual(config.read_bytes(), config_before)
        if MCP:
            initial = self.mcp("doctor")
            answer = self.mcp("doctor-configure", setupToken=initial["interactive_setup"]["setupToken"],
                              answers={"compose_ports": proposal})
            self.assertEqual(answer["compose_env_file"], ".env")
            self.assertEqual(answer["untrustedData"]["composePortResult"]["status"], "approved")
        else:
            approved = self.cli("doctor", "--compose-ports", json.dumps(proposal))
            self.assertIn("Compose ports approved", approved.stdout)
        self.assertIn(f"KAFKA_PORT={port}\n".encode(), env_file.read_bytes())
        self.assertTrue(env_file.read_bytes().endswith(previous))
        self.assertEqual(self.doctor_snapshot()["compose_env_file"], ".env")

    def test_missing_env_file_blocks_compose_lifecycle(self):
        with (self.repo / ".makevn/config").open("a") as config:
            config.write('MAKEVN_COMPOSE_ENV_FILE="missing.env"\n')
        for command in ("docker-up", "karate-docker-up", "docker-down"):
            result = self.cli(command, success=False)
            self.assertIn("MAKEVN_COMPOSE_ENV_FILE in .makevn/config", result.stdout + result.stderr)
        doctor = self.doctor_snapshot()
        for field in ("docker_bind_mounts", "docker_e2e_compose"):
            self.assertIn("missing.env", doctor[field]["note"])
        self.assertEqual(self.records(), [])

    def test_unknown_reset_options_do_not_touch_services(self):
        for prefix in ("docker", "karate-docker"):
            self.cli(prefix + "-reset", "--unknown", success=False)
        self.assertEqual(self.records(), [])


class PortConfigurationTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        sys.path.insert(0, str(ROOT / "libexec/makevn/docker"))

    @classmethod
    def tearDownClass(cls):
        sys.path.pop(0)

    def test_existing_assignment_precedes_dependent_interpolation(self):
        from port_config import file_with_ports

        original = (b"NOTE='first line\nKAFKA_PORT=1234\nlast line'\n"
                    b"export KAFKA_PORT = 9092 # old port\n"
                    b"ADVERTISED_LISTENERS=localhost:${KAFKA_PORT}\n")
        updated = file_with_ports(original, {"KAFKA_PORT": 19092})
        self.assertIn(b"export KAFKA_PORT = 19092 # old port\n"
                      b"ADVERTISED_LISTENERS=localhost:${KAFKA_PORT}\n", updated)
        self.assertIn(b"NOTE='first line\nKAFKA_PORT=1234\nlast line'\n", updated)
        self.assertEqual(file_with_ports(updated, {"KAFKA_PORT": 19092}), updated)

    def test_unavailable_ipv6_only_skips_implicit_probe(self):
        import errno
        from unittest.mock import patch
        from port_config import host_port_conflicts

        for code in (errno.EAFNOSUPPORT, errno.EADDRNOTAVAIL):
            with self.subTest(code=code), patch("port_config.socket.has_ipv6", True), \
                    patch("port_config.socket.socket") as create_socket:
                create_socket.side_effect = lambda family, kind: (
                    create_socket.return_value if family == socket.AF_INET else
                    self.raise_socket_error(code)
                )
                self.assertEqual(host_port_conflicts(ROOT, 19092, "tcp", None), [])
                self.assertEqual(len(host_port_conflicts(ROOT, 19092, "tcp", "::")), 1)

    @staticmethod
    def raise_socket_error(code):
        raise OSError(code, os.strerror(code))


if __name__ == "__main__":
    unittest.main(argv=[sys.argv[0]])
