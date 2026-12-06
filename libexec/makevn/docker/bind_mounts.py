"""Read-only bind-mount diagnostics; never provision containers or alter data."""
import json
from itertools import islice
from pathlib import Path
import shutil
import subprocess
import sys

from compose_args import compose_args
from logs import fixed_port_requests
from project_scope import project_args


def query(argv, cwd):
    try:
        return subprocess.run(argv, cwd=cwd, capture_output=True, text=True, timeout=15)
    except (OSError, subprocess.TimeoutExpired):
        return None


def compose_command(repo, compose, override, env_file=None):
    # Match commands/docker.sh: standalone first, then an available plugin.
    if shutil.which("docker-compose"):
        command = ["docker-compose"]
    else:
        version = query(["docker", "compose", "version"], repo)
        if version is None or version.returncode:
            return None
        command = ["docker", "compose"]
    return command + compose_args(repo, compose, override, env_file)


def source_samples(source):
    path = Path(source)
    if not path.exists():
        return None
    if path.is_file():
        return [""]
    # Bounded immediate samples, including hidden files; no content or secrets read.
    try:
        return [entry.name for entry in islice(path.iterdir(), 8) if entry.exists()]
    except OSError:
        return None


def diagnostics(mode, repo, compose, override="", profile=""):
    if not compose or not Path(compose).is_file():
        return {"status": "unavailable", "checks": []}
    try:
        command = compose_command(repo, compose, override)
    except ValueError as error:
        return {"status": "unavailable", "checks": [], "note": str(error)}
    if command is None:
        return {"status": "unavailable", "checks": [], "note": "No usable Docker Compose command found."}
    if profile:
        command += ["--profile", profile]
    result = query(command + ["config", "--format", "json"], repo)
    if result is None or result.returncode:
        return {"status": "unavailable", "checks": [], "note": "Resolved compose JSON unavailable; bind mounts were not verified."}
    try:
        model = json.loads(result.stdout)
        services = model["services"]
    except (ValueError, KeyError, TypeError):
        return {"status": "unavailable", "checks": []}
    checks = []
    for service, config in services.items():
        for volume in config.get("volumes", []):
            if not isinstance(volume, dict) or volume.get("type") != "bind":
                continue
            source, target = volume.get("source"), volume.get("target")
            if not source or not target:
                continue
            samples = source_samples(source)
            check = {"service": service, "source": source, "target": target, "status": "unverified"}
            if samples is None:
                check.update(status="warning", reason="Host source is missing or unreadable from this client; daemon visibility is unverified, not a confirmed mount failure. Remote daemon paths may differ.")
            elif not samples:
                check.update(status="empty_source", reason="Host source directory is empty; no entries are available for visibility comparison. This does not establish missing initialization data or a mount failure.")
            elif mode == "required":
                verify_visible(command, repo, service, target, samples, check)
            checks.append(check)
    failed = any(check["status"] == "error" for check in checks)
    report = {"status": "error" if failed else "checked", "checks": checks}
    if mode == "doctor":
        scoped = project_args(repo, compose)
        report["compose"] = {
            "scope": "worktree" if scoped else "compose",
            "project": scoped[-1] if scoped else model.get("name"),
            "publishedPorts": [
                {"service": service, "port": int(port), "protocol": protocol, "host": host}
                for service, port, protocol, host in fixed_port_requests(model)
            ],
        }
    return report


def verify_visible(command, repo, service, target, samples, check):
    ids = query(command + ["ps", "-q", service], repo)
    if ids is None or ids.returncode or not ids.stdout.strip():
        return
    for cid in ids.stdout.split():
        for sample in samples:
            destination = target.rstrip("/") + ("/" + sample if sample else "")
            visible = query(["docker", "exec", cid, "test", "-e", destination], repo)
            if visible is None or visible.returncode not in (0, 1) or visible.stderr.strip():
                check.update(status="unverified", reason="Container visibility probe unavailable (test executable/permissions/runtime).")
                return
            if visible.returncode == 1:
                check.update(
                    status="error",
                    reason=f"bind_mount_visibility_mismatch: sampled entry {sample or '.'!r} "
                    "is absent or inaccessible inside the container; check mount sharing and permissions.",
                )
                return
    check["status"] = "visible"


def main():
    mode, repo, compose = sys.argv[1:4]
    result = diagnostics(mode, repo, compose, *sys.argv[4:])
    if mode == "doctor":
        print(json.dumps(result))
    else:
        if result["status"] == "unavailable":
            print("Bind mount visibility unverified: resolved compose JSON unavailable.")
        for check in result["checks"]:
            if check["status"] in ("error", "warning", "unverified", "empty_source"):
                level = "info" if check["status"] == "empty_source" else check["status"]
                print(f"Bind mount {level}: {check['service']} {check['source']} -> {check['target']}: {check.get('reason', 'visibility not verified')}")
        if result["status"] == "error":
            print("Do not repeat tests or change credentials. Confirm mount sharing/checkout accessibility with the user, then recreate affected services and verify initialization. Do not reconfigure the VM or delete volumes without authorization.")
            return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
