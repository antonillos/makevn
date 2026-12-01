"""List literal Gherkin tags without starting the Karate runner."""

import os
import subprocess
import sys
from pathlib import Path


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


def changed_feature_paths(repo_root, karate_root, comparison_base):
    """Feature files added, updated or renamed against the comparison base."""
    git = ["git", "-C", str(repo_root)]
    result = subprocess.run(
        [*git, "diff", "--name-only", "--diff-filter=ACMR",
         f"{comparison_base}..HEAD", "--", "*.feature"],
        capture_output=True, text=True)
    if result.returncode != 0:
        sys.exit(f"Could not diff changed Karate features against {comparison_base}: {result.stderr.strip()}")
    relative = [line for line in result.stdout.splitlines() if line.endswith(".feature")]
    # Uncommitted work counts as changed too.
    result = subprocess.run(
        [*git, "diff", "--name-only", "--diff-filter=ACMR", "--", "*.feature"],
        capture_output=True, text=True)
    if result.returncode != 0:
        sys.exit(f"Could not diff uncommitted Karate features: {result.stderr.strip()}")
    relative.extend(line for line in result.stdout.splitlines() if line.endswith(".feature"))
    karate_prefix = os.path.relpath(karate_root, repo_root).replace(os.sep, "/") + "/"
    features = set()
    for path in relative:
        normalized = path.replace("\\", "/")
        if normalized.startswith(karate_prefix):
            features.add(Path(repo_root, normalized))
    return sorted(features)


def changed_tags(repo_root, karate_root, comparison_base):
    tags = set()
    for path in changed_feature_paths(repo_root, karate_root, comparison_base):
        if path.is_file() and not path.is_symlink():
            tags.update(feature_tags(path))
    return sorted(tags)


def main():
    if len(sys.argv) < 2:
        sys.exit(f"usage: {sys.argv[0]} KARATE_ROOT [--changed REPO_ROOT BASE]")
    root = Path(sys.argv[1])
    if len(sys.argv) >= 4 and sys.argv[2] == "--changed":
        tags = changed_tags(Path(sys.argv[3]), root, sys.argv[4])
        if not tags:
            print("No Karate tags in features changed against the comparison base.")
        for tag in tags[:OUTPUT_LIMIT]:
            print(tag)
        if len(tags) > OUTPUT_LIMIT:
            print(f"Showing {OUTPUT_LIMIT} of {len(tags)} changed Karate tags.")
        return
    tags = list_tags(root)
    if not tags:
        print("No literal Karate tags found.")
    for tag in tags[:OUTPUT_LIMIT]:
        print(tag)
    if len(tags) > OUTPUT_LIMIT:
        print(f"Showing {OUTPUT_LIMIT} of {len(tags)} Karate tags.")


if __name__ == "__main__":
    main()

