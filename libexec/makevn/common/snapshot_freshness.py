"""Report stale local Maven snapshots consumed by a POM outside its building reactor.

Compares SNAPSHOT dependencies of a consumer POM (for example an e2e Karate module
run after the reactor package) against artifacts just produced by the reactor.
A missing or older local JAR is a diagnostic hint for conventional artifacts.

Reads POM files and build output listings; never executes repository code.

Exit codes: 0 nothing stale, 3 stale snapshots found, 4 analysis incomplete.
"""
import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

from test_impact import maven_flag_tokens
from test_inventory import local_repository

STALE = 3
INDETERMINATE = 4


def parse(path):
    root = ET.fromstring(Path(path).read_text(encoding="utf-8"))
    for node in root.iter():
        node.tag = node.tag.rsplit("}", 1)[-1]
    return root


def root_properties(root):
    return {node.tag: (node.text or "").strip() for node in root.findall("./properties/*")}


def resolve_property(value, properties):
    if value is None:
        return None
    for _ in range(16):
        if "${" not in value:
            return value
        if "}" not in value or len(value) > 4096:
            return None
        key = value[value.index("${") + 2:value.index("}")]
        replacement = properties.get(key)
        if replacement is None:
            return None
        value = value.replace("${" + key + "}", replacement)
    return None


def coordinates(pom_path):
    root = parse(pom_path)
    parent = root.find("parent")
    group = (root.findtext("groupId")
             or (parent is not None and parent.findtext("groupId")))
    artifact = root.findtext("artifactId")
    version = (root.findtext("version")
               or (parent is not None and parent.findtext("version")))
    properties = root_properties(root)
    return tuple(resolve_property(value, properties) for value in (group, artifact, version))


def dependency_gavs(pom_path):
    """Declared unclassified JAR dependencies with an explicit version."""
    root = parse(pom_path)
    properties = root_properties(root)
    gavs = set()
    for dependency in root.findall("./dependencies/dependency"):
        if (dependency.findtext("type", "jar").strip() != "jar"
                or dependency.find("classifier") is not None
                or dependency.findtext("scope", "").strip() in {"system", "import"}):
            continue
        group = resolve_property(dependency.findtext("groupId"), properties)
        artifact = resolve_property(dependency.findtext("artifactId"), properties)
        version = resolve_property(dependency.findtext("version"), properties)
        if group and artifact and version:
            gavs.add((group, artifact, version))
    return gavs


def module_directories(base):
    """Every module directory under the reactor, depth first, circular-safe."""
    base = Path(base).resolve()
    seen = set()
    directories = []
    pending = [base]
    while pending:
        module = pending.pop()
        pom = module / "pom.xml"
        if module in seen or not pom.is_file():
            continue
        seen.add(module)
        directories.append(module)
        root = parse(pom)
        properties = root_properties(root)
        for node in root.findall("./modules/module"):
            relative = resolve_property(node.text, properties)
            if not relative:
                continue
            child = (module / relative).resolve()
            if base in child.parents or child == base:
                if child.is_dir():
                    pending.append(child)
    return directories


def valid_coordinate(value):
    return value and ".." not in value and re.fullmatch(r"[A-Za-z0-9_][A-Za-z0-9_.-]*", value)


def reactor_snapshot_outputs(reactor_pom):
    """Match only conventional main JARs with the same full coordinates."""
    outputs = {}
    for module in module_directories(Path(reactor_pom).parent):
        group, artifact, version = coordinates(module / "pom.xml")
        if not all(map(valid_coordinate, (group, artifact, version))) or not version.endswith("-SNAPSHOT"):
            continue
        jar = module / "target" / f"{artifact}-{version}.jar"
        if jar.is_file():
            outputs[(group, artifact, version)] = jar.stat().st_mtime
    return outputs


def resolved_snapshot_path(group, artifact, version, local_repo):
    return (Path(local_repo) / group.replace(".", "/") / artifact / version
            / f"{artifact}-{version}.jar")


def stale_snapshots(consumer_pom, reactor_pom, local_repo):
    """List stale entries: resolved snapshot missing or older than the reactor output."""
    reactor = reactor_snapshot_outputs(reactor_pom)
    stale = []
    for group, artifact, version in sorted(dependency_gavs(consumer_pom)):
        if not version.endswith("-SNAPSHOT"):
            continue
        reactor_mtime = reactor.get((group, artifact, version))
        if reactor_mtime is None:
            continue
        resolved = resolved_snapshot_path(group, artifact, version, local_repo)
        resolved_mtime = resolved.stat().st_mtime if resolved.is_file() else None
        if resolved_mtime is None or resolved_mtime < reactor_mtime:
            stale.append({
                "gav": f"{group}:{artifact}",
                "version": version,
                "resolved": str(resolved),
                "resolved_mtime": resolved_mtime,

                "reactor_mtime": reactor_mtime,
            })
    return stale


def main():
    if len(sys.argv) < 3:
        sys.exit(f"usage: {sys.argv[0]} CONSUMER_POM REACTOR_POM [LOCAL_REPO | --repo-root ROOT]")
    consumer_pom = Path(sys.argv[1])
    reactor_pom = Path(sys.argv[2])
    try:
        args = sys.argv[3:]
        if len(args) == 2 and args[0] == "--repo-root":
            for directory in {Path(args[1]), consumer_pom.parent, reactor_pom.parent}:
                if any("maven.repo.local" in flag or flag.startswith(
                    ("-s", "-gs", "--settings", "--global-settings")
                ) for flag in maven_flag_tokens(directory)):
                    raise ValueError("custom Maven settings or local repository flags")
            args = []
        local_repo = args[0] if args else local_repository()
        stale = stale_snapshots(consumer_pom, reactor_pom, local_repo)
    except (OSError, ValueError, ET.ParseError) as exc:
        print(f"Could not analyze snapshot freshness: {exc}", file=sys.stderr)
        sys.exit(INDETERMINATE)
    for entry in stale:
        resolved_state = "missing" if entry["resolved_mtime"] is None else "older"
        print(f"{entry['gav']}:{entry['version']} {resolved_state} "
              f"resolved={entry['resolved']} "
              f"resolved_mtime={entry['resolved_mtime']} "
              f"reactor_output_mtime={entry['reactor_mtime']}")
    if stale:
        sys.exit(STALE)


if __name__ == "__main__":
    main()
