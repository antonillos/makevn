"""List literal Gherkin tags without starting the Karate runner."""

import os
import re
import sys
from pathlib import Path


TAG = re.compile(r"@[\w.-]+(?:=[\w.,:-]+)?")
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
                    if TAG.fullmatch(word):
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


if __name__ == "__main__":
    try:
        tags = list_tags(Path(sys.argv[1]))
    except (OSError, UnicodeError) as exc:
        sys.exit(f"Could not read Karate feature tags: {exc}")
    if not tags:
        print("No literal Karate tags found.")
    for tag in tags[:OUTPUT_LIMIT]:
        print(tag)
    if len(tags) > OUTPUT_LIMIT:
        print(f"Showing {OUTPUT_LIMIT} of {len(tags)} Karate tags.")
