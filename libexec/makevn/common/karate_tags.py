"""List literal Gherkin tags without starting the Karate runner."""

import os
import subprocess
import sys
from pathlib import Path

from changes_base import detect, resolve


OUTPUT_LIMIT = 100


def feature_tags(path):
    delimiter = None
    with path.open(encoding="utf-8-sig") as feature:
        for line in feature:
            line = line.strip()
            if delimiter:
                if line == delimiter:
                    delimiter = None
            elif line.startswith(('"""', '```')):
                delimiter = line[:3]
            elif line.startswith("@"):
                for word in line.split():
                    if word.startswith("#"):
                        break
                    if word.startswith("@") and len(word) > 1 and word.isprintable():
                        yield word


def list_tags(root):
    tags = set()
    for directory, children, names in os.walk(root):
        children[:] = [
            name for name in children if name != "target" and not name.startswith(".")
        ]
        for name in names:
            if not name.endswith(".feature"):
                continue
            path = Path(directory, name)
            if not path.is_symlink() and path.is_file():
                tags.update(feature_tags(path))
    return sorted(tags)


def git_paths(repo, *args):
    result = subprocess.run(
        ["git", "-C", str(repo), "--literal-pathspecs", *args], capture_output=True, check=True
    )
    return {Path(os.fsdecode(path)) for path in result.stdout.split(b"\0") if path}


def changed_tags(repo, root):
    reference = detect(repo).removesuffix("...HEAD")
    _, base = resolve(repo, reference)
    scope = root.relative_to(repo)
    paths = git_paths(repo, "diff", "--name-only", "-z", "--diff-filter=ACMR", base, "--", str(scope))
    paths |= git_paths(repo, "ls-files", "-z", "--others", "--exclude-standard", "--", str(scope))
    tags = set()
    for path in paths:
        relative = path.relative_to(scope)
        if path.suffix != ".feature" or any(
            part == "target" or part.startswith(".") for part in relative.parts[:-1]
        ):
            continue
        feature = repo / path
        if not feature.is_symlink() and feature.is_file():
            tags.update(feature_tags(feature))
    return sorted(tags)


def main():
    root = Path(sys.argv[1])
    changed = len(sys.argv) > 2 and sys.argv[2] == "--changed-tags"
    tags = changed_tags(Path(sys.argv[3]), root) if changed else list_tags(root)
    if not tags:
        print("No Karate tags in features changed against the comparison base."
              if changed else "No literal Karate tags found.")
    for tag in tags[:OUTPUT_LIMIT]:
        print(tag)
    if len(tags) > OUTPUT_LIMIT:
        kind = "changed Karate" if changed else "Karate"
        print(f"Showing {OUTPUT_LIMIT} of {len(tags)} {kind} tags.")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as exc:
        sys.exit(f"Could not read Karate feature tags: {exc}")

