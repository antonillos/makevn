"""Check host-side connectivity to declared Kafka bootstrap endpoints."""

import re
import socket
import sys


ENDPOINT = re.compile(r"(?:\[([a-fA-F0-9:.]+)\]|([a-zA-Z0-9_.-]+)):([0-9]{1,5})")


def parse_endpoints(value):
    endpoints = []
    for endpoint in value.split(","):
        match = ENDPOINT.fullmatch(endpoint.strip())
        if not match or not 1 <= int(match[3]) <= 65535:
            raise ValueError("use a comma-separated list of Kafka host:port endpoints")
        endpoints.append((match[1] or match[2], int(match[3])))
    if len(endpoints) > 8:
        raise ValueError("configure at most eight Kafka bootstrap endpoints")
    return endpoints


def check(endpoints):
    for host, port in endpoints:
        try:
            with socket.create_connection((host, port), timeout=1):
                return True
        except OSError:
            continue
    return False


def main(value):
    try:
        endpoints = parse_endpoints(value)
    except ValueError as error:
        print(f"Kafka bootstrap preflight: {error}.", file=sys.stderr)
        return 2
    if check(endpoints):
        return 0
    names = ", ".join(f"[{host}]:{port}" if ":" in host else f"{host}:{port}"
                      for host, port in endpoints)
    print(f"Kafka bootstrap preflight failed: no TCP connection to {names}. "
          "Check the worktree's published ports and the bootstrap servers used by Maven.",
          file=sys.stderr)
    return 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1]))
