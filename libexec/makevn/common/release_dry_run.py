"""Create a private Git checkout for a local Maven release preview."""

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
from contextlib import suppress
from pathlib import Path


def git(repo, *args, preserve_whitespace=False):
    output = subprocess.check_output(
        ["git", "-c", "core.hooksPath=/dev/null", "-C", str(repo), *args],
        env={name: value for name, value in os.environ.items() if not name.startswith("GIT_")},
        text=True, stdin=subprocess.DEVNULL,
    )
    return output if preserve_whitespace else output.strip()


def configure_pom(pom, checkout):
    parser = ET.XMLParser(target=ET.TreeBuilder(insert_comments=True, insert_pis=True))
    tree = ET.parse(pom, parser=parser)
    project = tree.getroot()
    namespace = project.tag.rpartition("}")[0] + "}" if "}" in project.tag else ""
    if namespace:
        ET.register_namespace("", namespace[1:-1])

    def child(parent, name):
        tag = namespace + name
        element = parent.find(tag)
        return element if element is not None else ET.SubElement(parent, tag)

    def identified_child(parent, name, key, value):
        for element in parent.findall(namespace + name):
            if element.findtext(namespace + key) == value:
                return element
        element = ET.SubElement(parent, namespace + name)
        child(element, key).text = value
        return element

    scm = child(project, "scm")
    for index, name in enumerate(("connection", "developerConnection")):
        tag = namespace + name
        element = scm.find(tag)
        if element is None:
            element = ET.Element(tag)
            scm.insert(index, element)
        element.text = "scm:git:" + checkout.as_uri()

    def configure_preview(plugin):
        execution = identified_child(child(plugin, "executions"), "execution", "id", "default-cli")
        config = child(execution, "configuration")
        for name, value in {
            "releaseStrategyId": "default",
            "dryRun": "true",
            "resume": "false",
            "pushChanges": "false",
        }.items():
            child(config, name).text = value

    plugins = child(child(project, "build"), "plugins")
    plugin = next((
        candidate for candidate in plugins.findall(namespace + "plugin")
        if candidate.findtext(namespace + "artifactId") == "maven-release-plugin"
        and candidate.findtext(namespace + "groupId", "org.apache.maven.plugins")
        == "org.apache.maven.plugins"
    ), None)
    if plugin is None:
        plugin = ET.SubElement(plugins, namespace + "plugin")
        child(plugin, "groupId").text = "org.apache.maven.plugins"
        child(plugin, "artifactId").text = "maven-release-plugin"
    configure_preview(plugin)

    # Active project profiles can override plugin settings at model merge time.
    for scope in ("build/plugins/plugin", "build/pluginManagement/plugins/plugin"):
        path = "/".join(namespace + name for name in ("profiles/profile/" + scope).split("/"))
        for profile_plugin in project.findall(path):
            artifact = profile_plugin.findtext(namespace + "artifactId")
            group = profile_plugin.findtext(namespace + "groupId", "org.apache.maven.plugins")
            if artifact == "maven-release-plugin" and group == "org.apache.maven.plugins":
                configure_preview(profile_plugin)
    tree.write(pom, encoding="utf-8", xml_declaration=True)


def copy_makevn_configuration(repo, checkout):
    state = checkout / ".makevn"
    if state.is_symlink():
        raise ValueError("The isolated MakeVN state directory cannot be a symbolic link.")
    for name in ("config", "profile.env"):
        source = repo / ".makevn" / name
        target = state / name
        if source.is_file() and not target.exists() and not target.is_symlink():
            state.mkdir(exist_ok=True)
            shutil.copyfile(source, target)
    with (checkout / ".git/info/exclude").open("a", encoding="utf-8") as excludes:
        excludes.write("\n/.makevn/\n")


def dirty_worktree_message(status):
    limit = 10
    rows = status.splitlines()
    preview = [f"  {row[:200]}..." if len(row) > 200 else f"  {row}" for row in rows[:limit]]
    if len(rows) > limit:
        preview.append(f"  ... {len(rows) - limit} more status entries")
    return "Commit tracked changes before previewing a release.\nGit status (tracked files):\n" + "\n".join(preview)


def prepare_checkout(repo, maven_base):
    relative_base = maven_base.relative_to(repo)
    revision = git(repo, "rev-parse", "--verify", "HEAD")
    status = git(repo, "--no-optional-locks", "-c", "core.quotePath=true", "status",
                 "--porcelain=v1", "--untracked-files=no", preserve_whitespace=True)
    if status:
        if preflight_output := os.environ.get("MAKEVN_MCP_RELEASE_PREFLIGHT_OUT"):
            with suppress(OSError):
                Path(preflight_output).write_text("dirty-worktree", encoding="ascii")
        raise ValueError(dirty_worktree_message(status))
    directory = Path(tempfile.mkdtemp(prefix="makevn-release-preview-")).resolve()
    checkout = directory / "checkout"
    try:
        git(repo, "clone", "--quiet", "--no-local", "--no-checkout", "--", str(repo), str(checkout))
        branch = git(repo, "branch", "--show-current") or "makevn-release-preview"
        git(checkout, "checkout", "--quiet", "-B", branch, revision)
        git(checkout, "remote", "remove", "origin")
        copy_makevn_configuration(repo, checkout)
        pom = checkout / relative_base / "pom.xml"
        if not pom.resolve().is_relative_to(checkout) or pom.is_symlink() or not pom.is_file():
            raise ValueError("The Maven project POM must be a tracked file inside the checkout.")
        if (pom.parent / "release.properties").exists() or (pom.parent / "release.properties").is_symlink():
            raise ValueError("The committed revision already contains Maven release state.")
        configure_pom(pom, checkout)
        # Maven checks Git status before generating its preview POMs.
        git(checkout, "update-index", "--assume-unchanged", "--", str(pom.relative_to(checkout)))
    except BaseException:
        shutil.rmtree(directory)
        raise
    return checkout


def pom_version(pom):
    if pom.is_symlink() or not pom.is_file():
        return None
    try:
        project = ET.parse(pom).getroot()
        return project.findtext("{*}version") or project.findtext("{*}parent/{*}version")
    except (OSError, ET.ParseError):
        return None


def preview_artifacts(checkout):
    artifacts, without_previews = [], []
    for path in git(checkout, "ls-files", "-z", "--", "pom.xml", "*/pom.xml").split("\0"):
        source = checkout / path
        if not path or not source.resolve().is_relative_to(checkout):
            continue
        entry = {"pom": path}
        for key, suffix in (("release", ".tag"), ("development", ".next")):
            preview = source.with_name(source.name + suffix)
            if preview.is_file() and not preview.is_symlink():
                entry[key] = {"path": path + suffix, "version": pom_version(preview)}
        if len(entry) > 1:
            artifacts.append(entry)
        else:
            without_previews.append({"pom": path, "version": pom_version(source)})
    return artifacts, without_previews


def preview_from_log(log):
    evidence = {"tag": None, "preparationGoals": None, "completionGoals": None}
    phase = None
    ansi = re.compile(r"\x1b\[[0-?]*[ -/]*[@-~]")
    with log.open(encoding="utf-8", errors="replace") as stream:
        for raw in stream:
            line = ansi.sub("", raw).strip()
            if re.match(r"^\[INFO\]\s+\d+/\d+ prepare:", line):
                phase = line.split("prepare:", 1)[1].split()[0]
            match = re.fullmatch(r"\[INFO\]\s+Executing goals '(.+)'\.\.\.", line)
            if match and phase in ("run-preparation-goals", "run-completion-goals"):
                key = "preparationGoals" if phase == "run-preparation-goals" else "completionGoals"
                evidence[key] = match[1]
            match = re.fullmatch(r"\[INFO\]\s+with label '(.+)'", line)
            if match and phase == "scm-tag":
                evidence["tag"] = match[1]
    return evidence


def summarize_preview(checkout, maven_base):
    artifacts, without_previews = preview_artifacts(checkout)
    root = maven_base / "pom.xml"
    log = checkout / ".makevn/logs/release-prepare-dry-run.log"
    return {
        "checkout": str(checkout),
        "logPath": str(log),
        "strategy": "default",
        "customStrategyPhasesIncluded": False,
        "releaseVersion": pom_version(root.with_name("pom.xml.tag")),
        "developmentVersion": pom_version(root.with_name("pom.xml.next")),
        "previews": artifacts,
        "pomsWithoutPreviews": without_previews,
        **preview_from_log(log),
    }


if __name__ == "__main__":
    if sys.argv[1] == "summary":
        try:
            print("Release preview summary: " + json.dumps(summarize_preview(Path(sys.argv[2]), Path(sys.argv[3]))))
        except (OSError, subprocess.CalledProcessError) as error:
            print(f"Release preview summary unavailable: {error}", file=sys.stderr)
        sys.exit(0)
    try:
        print(prepare_checkout(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()))
    except (OSError, ValueError, ET.ParseError, subprocess.CalledProcessError) as error:
        sys.exit(f"Could not create isolated Maven release preview: {error}")
