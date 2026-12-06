"""Build the global arguments shared by MakeVN's Compose operations."""

import os
from pathlib import Path
import sys

from project_scope import project_args


def compose_args(repo, compose, override, env_file=None):
    args = project_args(repo, compose)
    configured = env_file or os.environ.get("MAKEVN_COMPOSE_ENV_FILE")
    if configured:
        env_file = Path(repo) / configured
        if not env_file.is_file():
            raise ValueError(f"MAKEVN_COMPOSE_ENV_FILE in .makevn/config does not point to a file: {str(env_file)!r}")
        args += ["--env-file", str(env_file)]
    args += ["-f", str(Path(compose).resolve())]
    if override and Path(override).is_file():
        args += ["-f", str(Path(override).resolve())]
    if any("\n" in arg for arg in args):
        raise ValueError("MakeVN Compose paths cannot contain newlines.")
    return args


if __name__ == "__main__":
    try:
        print(*compose_args(*sys.argv[1:]), sep="\n")
    except ValueError as error:
        sys.exit(str(error))
