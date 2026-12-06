"""Validate proposed Compose host ports before replacing the worktree environment file."""

import errno
import ipaddress
import json
import os
from pathlib import Path
import re
import socket
import stat
import tempfile

from bind_mounts import compose_command, query
from logs import addresses_overlap, fixed_port_requests, published_port_conflicts


HEADER = b"# BEGIN MAKEVN COMPOSE PORTS"
FOOTER = b"# END MAKEVN COMPOSE PORTS"
BLOCK = re.compile(rb"(?m)^" + HEADER + rb"\r?\n((?:[A-Za-z_][A-Za-z0-9_]*=[0-9]+\r?\n)+)"
                   + FOOTER + rb"(?:\r?\n|\Z)")


# Match whole assignments so a multiline quoted value is never edited as a key.
DOTENV_ASSIGNMENT = re.compile(
    rb"""(?m)^([ \t]*(?:export[ \t]+)?([A-Za-z_][A-Za-z0-9_]*)[ \t]*[=:][ \t]*)"""
    rb"""('(?:\\.|[^'\\])*'|"(?:\\.|[^"\\])*"|[^'"\r\n][^\r\n]*?|)([ \t]+#[^\r\n]*)?[ \t]*(?=\r?$)"""
)


class PortConflict(ValueError):
    def __init__(self, conflicts):
        self.conflicts = conflicts
        super().__init__("; ".join(item["reason"] for item in conflicts))


def proposed_ports(value):
    if not isinstance(value, dict) or not value:
        raise ValueError("compose_ports requires a nonempty object mapping environment names to host ports.")
    for name, port in value.items():
        if not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", name) or type(port) is not int or not 1 <= port <= 65535:
            raise ValueError(f"Invalid Compose port proposal for {name!r}; use an environment name and an integer from 1 to 65535.")
        if name in os.environ:
            raise ValueError(f"{name} is exported in the current environment and would override the environment file.")
    return value


def file_with_ports(original, ports):
    matches = list(BLOCK.finditer(original))
    if (len(matches) > 1 or original.splitlines().count(HEADER) != len(matches)
            or original.splitlines().count(FOOTER) != len(matches)):
        raise ValueError("The MakeVN Compose port block in the environment file is malformed.")
    values = {}
    if matches:
        values.update(line.decode().split("=", 1) for line in matches[0][1].splitlines())
    values.update(ports)
    if matches:
        start, end = matches[0].span()
        original = original[:start] + original[end:]

    managed = {name.encode(): str(port).encode() for name, port in values.items()}

    def update_assignment(match):
        if match[2] not in managed:
            return match[0]
        return match[1] + managed[match[2]] + match[0][match.end(3) - match.start():]

    original = DOTENV_ASSIGNMENT.sub(update_assignment, original)
    assignments = b"".join(key + b"=" + port + b"\n" for key, port in sorted(managed.items()))
    return HEADER + b"\n" + assignments + FOOTER + b"\n" + original


def checked_output(repo, command, error):
    result = query(command, repo)
    if result is None or result.returncode:
        raise ValueError(error)
    return result.stdout.strip()


def require_local_docker(repo):
    endpoint = os.environ.get("DOCKER_HOST")
    context = os.environ.get("DOCKER_CONTEXT")
    if context or not endpoint:
        command = ["docker", "context", "inspect", "--format", "{{.Endpoints.docker.Host}}"]
        if context:
            command.append(context)
        endpoint = checked_output(repo, command, "Docker context could not be verified.")
    if not endpoint.startswith("unix://"):
        raise ValueError("Compose port configuration requires a local Docker socket to verify host ports.")


def docker_port_conflicts(repo, requests):
    ids = checked_output(repo, ["docker", "ps", "-q"], "Running Docker containers could not be checked.").split()
    if not ids:
        return []
    records = json.loads(checked_output(repo, ["docker", "inspect", *ids], "Docker port bindings could not be verified."))
    if not isinstance(records, list) or len(records) != len(ids) or any(
        not any(record.get("Id", "").startswith(container) for record in records) for container in ids
    ):
        raise ValueError("Docker did not return port bindings for every running container.")
    labels = {record["Name"].lstrip("/"): record.get("Config", {}).get("Labels") or {}
              for record in records}
    conflicts = []
    for conflict in published_port_conflicts(requests, records, {}):
        owner = labels[conflict["container"]].get("com.docker.compose.service")
        working_dir = conflict.get("workingDir")
        worktree = owning_worktree(working_dir)
        owner_context = [item for item in (owner, conflict.get("project"), worktree or working_dir) if item]
        suffix = " (" + ", ".join(owner_context) + ")" if owner_context else ""
        reason = (f"{conflict['protocol'].upper()} port {conflict['port']} is published by Docker "
                  f"container {conflict['container']}{suffix}.")
        conflicts.append(dict(conflict, source="docker", port=int(conflict["port"]),
                              ownerService=owner, worktree=worktree, reason=reason))
    return conflicts


def owning_worktree(directory):
    if not directory or not Path(directory).is_absolute():
        return None
    path = Path(directory)
    return next((str(parent) for parent in (path, *path.parents) if (parent / ".git").exists()), None)


def listening_processes(repo, port, protocol):
    command = ["lsof", "-nP", f"-i{protocol.upper()}:{port}", "-Fpc"]
    if protocol == "tcp":
        command.append("-sTCP:LISTEN")
    result = query(command, repo)
    if result is None or result.returncode:
        return []
    processes = []
    pid = None
    for line in result.stdout.splitlines():
        if line.startswith("p") and line[1:].isdigit():
            pid = int(line[1:])
        if line.startswith("c") and pid is not None:
            processes.append({"pid": pid, "command": line[1:]})
            pid = None
    return processes


def host_port_conflicts(repo, port, protocol, host):
    if protocol not in ("tcp", "udp"):
        raise ValueError(f"Cannot verify {protocol.upper()} host port {port}.")
    addresses = [host] if host else ["0.0.0.0"]
    if not host and socket.has_ipv6:
        addresses.append("::")
    conflicts = []
    for address in addresses:
        version = ipaddress.ip_address(address).version
        family = socket.AF_INET6 if version == 6 else socket.AF_INET
        kind = socket.SOCK_STREAM if protocol == "tcp" else socket.SOCK_DGRAM
        try:
            with socket.socket(family, kind) as probe:
                if family == socket.AF_INET6 and not host:
                    probe.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 1)
                probe.bind((address, int(port)))
        except OSError as error:
            if not host and family == socket.AF_INET6 and error.errno in (
                errno.EAFNOSUPPORT, errno.EADDRNOTAVAIL, errno.EPROTONOSUPPORT
            ):
                continue
            processes = listening_processes(repo, port, protocol) if error.errno == errno.EADDRINUSE else []
            owners = ", ".join(f"{process['command']} (PID {process['pid']})" for process in processes)
            reason = f"{protocol.upper()} port {port} is unavailable on {address}: {error.strerror}."
            if owners:
                reason += f" Host processes on that port: {owners}."
            conflicts.append({"source": "host", "port": int(port), "protocol": protocol,
                              "host": address, "processes": processes, "reason": reason})
    return conflicts


def resolved_ports(repo, stacks, candidate):
    ports = {}
    for name, compose in stacks.items():
        if compose in ("", "none", "not found"):
            continue
        if not Path(compose).is_file():
            raise ValueError(f"Resolve the {name} Compose selection before configuring ports.")
        override = Path(compose).with_name("docker-compose.override.yml")
        command = compose_command(repo, compose, override, env_file=candidate)
        if command is None:
            raise ValueError("Docker Compose is unavailable.")
        if name == "Karate" and os.environ.get("PROFILE"):
            command += ["--profile", os.environ["PROFILE"]]
        model = json.loads(checked_output(repo, command + ["config", "--format", "json"],
                                          f"The {name} Compose model could not be resolved with the proposed ports."))
        ports[name] = list(fixed_port_requests(model))
    return ports


def effective_ports(stacks, proposed):
    wanted = {str(port) for port in proposed.values()}
    matches = set()
    for name, stack_ports in stacks.items():
        for index, request in enumerate(stack_ports):
            service, port, protocol, host = request
            if port not in wanted:
                continue
            for other_service, other_port, other_protocol, other_host in stack_ports[:index]:
                if (port == other_port and protocol == other_protocol
                        and (addresses_overlap(host, other_host) or addresses_overlap(other_host, host))):
                    reason = f"{name} services {service} and {other_service} both publish {protocol.upper()} port {port}."
                    raise PortConflict([{"source": "compose", "stack": name, "port": int(port),
                                         "protocol": protocol, "services": [service, other_service],
                                         "reason": reason}])
            matches.add(request)
    missing = wanted - {port for _, port, _, _ in matches}
    if missing:
        raise ValueError("The proposed ports are not published by the selected Compose stacks: " + ", ".join(sorted(missing)))
    return sorted(matches, key=lambda request: (int(request[1]), request[2], request[3] or "", request[0]))


def verify_port_variables(repo, stacks, candidate, content, ports, published):
    # A requested value could already appear in the model by coincidence.
    # Resolve distinct temporary values to confirm that the variables control published ports.
    excluded = {int(port) for bindings in published.values() for _, port, _, _ in bindings}
    available = (port for port in range(65535, 0, -1) if port not in excluded)
    sentinels = dict(zip(ports, available))
    if len(sentinels) != len(ports):
        raise ValueError("Too many Compose port variables in one proposal.")
    candidate.write_bytes(file_with_ports(content, sentinels))
    effective_ports(resolved_ports(repo, stacks, candidate), sentinels)
    candidate.write_bytes(content)


def save_ports(repo, path, stacks, proposed, save_selection=None):
    """Check all proposed bindings before the single atomic environment-file write."""
    ports = proposed_ports(proposed)
    if path.is_symlink() or (path.exists() and not path.is_file()):
        raise ValueError("The Compose environment file must be a regular file in this worktree.")
    path.resolve().relative_to(Path(repo).resolve())
    original = path.read_bytes() if path.exists() else None
    content = file_with_ports(original or b"", ports)
    with tempfile.NamedTemporaryFile(prefix=".makevn-ports-", dir=path.parent, delete=False) as staged:
        candidate = Path(staged.name)
    try:
        # Keep Compose's dotenv parsing as the source of truth. No dotenv values are logged.
        candidate.write_bytes(content)
        mode = stat.S_IMODE(path.stat().st_mode) if original is not None else 0o600
        require_local_docker(repo)
        published = resolved_ports(repo, stacks, candidate)
        requests = effective_ports(published, ports)
        verify_port_variables(repo, stacks, candidate, content, ports, published)
        conflicts = docker_port_conflicts(repo, requests)
        docker_bindings = {(item["port"], item["protocol"], item["requestedHost"]) for item in conflicts}
        bindings = {(int(port), protocol, host) for _, port, protocol, host in requests}
        for port, protocol, host in sorted(bindings - docker_bindings, key=lambda item: (*item[:2], item[2] or "")):
            conflicts.extend(host_port_conflicts(repo, port, protocol, host))
        if conflicts:
            raise PortConflict(conflicts)
        current = path.read_bytes() if path.is_file() and not path.is_symlink() else None
        if current != original or path.is_symlink():
            raise ValueError("The Compose environment file changed during validation. Submit the proposal again.")
        candidate.chmod(mode)
        os.replace(candidate, path)
        if save_selection is not None:
            try:
                save_selection()
            except (OSError, ValueError):
                if not path.is_symlink() and path.read_bytes() == content:
                    if original is None:
                        path.unlink()
                    else:
                        fd = os.open(candidate, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
                        with os.fdopen(fd, "wb") as backup:
                            backup.write(original)
                        candidate.chmod(mode)
                        os.replace(candidate, path)
                raise
    finally:
        candidate.unlink(missing_ok=True)
