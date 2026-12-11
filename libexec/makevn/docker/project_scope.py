"""Select a stable Compose project name for an isolated checkout."""

import hashlib
import os
from pathlib import Path
import subprocess
import sys


def project_args(repo, compose):
    binary = os.environ.get("MAKEVN_RUST_RUNTIME")
    if binary and os.access(binary, os.X_OK) and Path(compose).is_file():
        return subprocess.check_output(
            [binary, "--makevn-compose-scope", repo, compose], text=True,
        ).splitlines()
    if os.environ.get("MAKEVN_COMPOSE_PROJECT_SCOPE") != "worktree":
        return []
    identity = f"{Path(repo).resolve()}\0{Path(compose).resolve()}"
    digest = hashlib.sha256(os.fsencode(identity)).hexdigest()[:20]
    return ["-p", f"makevn-{digest}"]


if __name__ == "__main__":
    for argument in project_args(*sys.argv[1:]):
        print(argument)
