"""Report stale local Maven snapshots consumed by a POM outside its building reactor.

Compares SNAPSHOT dependencies of a consumer POM (for example an e2e Karate module
run after the reactor package) against artifacts just produced by the reactor.
A missing or older resolved snapshot means the consumer will test against
outdated classes.

Reads POM files and build output listings; never executes repository code.

Exit codes: 0 nothing stale, 3 stale snapshots found, 4 analysis incomplete.
"""
import os
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

STALE = 3
INDETERMINATE = 4


def parse(path):
    root = ET.fromstring(Path(path).read_text(encoding="utf-8"))
    for node in root.iter():
        node.tag = node.tag.rsplit("}", 1)[-1]
    return root


def root_properties(root):
    return {node.tag: (node.text or "").strip()
            for node in (root.find("properties") or [])}


def resolve_property(value, properties):
    if value is None:
        return None
    while "${" in value and "}" in value:
        key = value[value.index("${") + 2:value.index("}")]
        replacement = properties.get(key)
        if replacement is None:
            return None
        value = value.replace("${" + key + "}", replacement)
    return value


def coordinates(pom_path):
    root = parse(pom_path)
    parent = root.find("parent")
    group = (root.findtext("groupId")
             or (parent is not None and parent.findtext("groupId")))
    artifact = root.findtext("artifactId")
    version = (root.findtext("version")
               or (parent is not None and parent.findtext("version")))
    return group, artifact, version


def dependency_gavs(pom_path):
    """GA -> resolved literal version for dependencies with an explicit version."""
    root = parse(pom_path)
    properties = root_properties(root)
    gavs = {}
    for dependency in root.iter("dependency"):
        group = resolve_property(dependency.findtext("groupId"), properties)
        artifact = resolve_property(dependency.findtext("artifactId"), properties)
        version = resolve_property(dependency.findtext("version"), properties)
        if group and artifact and version:
            gavs[(group, artifact)] = version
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


def reactor_snapshot_outputs(reactor_pom):
    """GA -> newest build-output mtime for every SNAPSHOT module in the reactor."""
    outputs = {}
    for module in module_directories(Path(reactor_pom).parent):
        group, artifact, version = coordinates(module / "pom.xml")
        if not (group and artifact and version and version.endswith("-SNAPSHOT")):
            continue
        mtime = newest_output_mtime(module / "target")
        if mtime is not None:
            outputs[(group, artifact)] = (version, mtime)
    return outputs


def newest_output_mtime(target):
    """Newest modification time across target and its classes directories."""
    if target.is_file():
        return target.stat().st_mtime
    newest = None
    for name in ("classes",):
        candidates = [target / name, target / f"{name}.jar"]
        for candidate in candidates:
            if candidate.is_file():
                candidate_mtime = candidate.stat().st_mtime
            elif candidate.is_dir():
                candidate_mtime = newest_mtime(candidate)
            else:
                continue
            newest = max(newest or 0, candidate_mtime)
    if not (target / "classes").exists() and target.is_dir():
        newest = max(newest or 0, newest_mtime(target))
    return newest


def newest_mtime(directory):
    newest = 0
    for path in directory.rglob("*"):
        try:
            newest = max(newest, path.stat().st_mtime)
        except OSError:
            continue
    return newest


def resolved_snapshot_path(group, artifact, version, local_repo):
    return (Path(local_repo) / group.replace(".", "/") / artifact / version
            / f"{artifact}-{version}.jar")


def stale_snapshots(consumer_pom, reactor_pom, local_repo):
    """List stale entries: resolved snapshot missing or older than the reactor output."""
    reactor = reactor_snapshot_outputs(reactor_pom)
    stale = []
    for (group, artifact), version in dependency_gavs(consumer_pom).items():
        if not version.endswith("-SNAPSHOT"):
            continue
        reactor_entry = reactor.get((group, artifact))
        if reactor_entry is None:
            continue
        reactor_version, reactor_mtime = reactor_entry
        resolved = resolved_snapshot_path(group, artifact, version, local_repo)
        resolved_mtime = resolved.stat().st_mtime if resolved.is_file() else None
        if resolved_mtime is None or resolved_mtime < reactor_mtime:
            stale.append({
                "gav": f"{group}:{artifact}",
                "version": version,
                "resolved": str(resolved),
                "resolved_mtime": resolved_mtime,
                "reactor_version": reactor_version,
                "reactor_mtime": reactor_mtime,
            })
    return stale


def main():
    if len(sys.argv) < 3:
        sys.exit(f"usage: {sys.argv[0]} CONSUMER_POM REACTOR_POM [LOCAL_REPO]")
    consumer_pom = Path(sys.argv[1])
    reactor_pom = Path(sys.argv[2])
    local_repo = sys.argv[3] if len(sys.argv) > 3 else os.path.expanduser("~/.m2/repository")
    try:
        stale = stale_snapshots(consumer_pom, reactor_pom, local_repo)
    except (OSError, ET.ParseError) as exc:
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
