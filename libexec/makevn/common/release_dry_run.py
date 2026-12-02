"""Create a private Git checkout for a local Maven release preview."""

import os
import shutil
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
from pathlib import Path


def git(repo, *args):
    return subprocess.check_output(
        ["git", "-c", "core.hooksPath=/dev/null", "-C", str(repo), *args],
        env={name: value for name, value in os.environ.items() if not name.startswith("GIT_")},
        text=True, stdin=subprocess.DEVNULL,
    ).strip()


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


def prepare_checkout(repo, maven_base):
    relative_base = maven_base.relative_to(repo)
    revision = git(repo, "rev-parse", "--verify", "HEAD")
    if git(repo, "--no-optional-locks", "status", "--porcelain", "--untracked-files=no"):
        raise ValueError("Commit tracked changes before previewing a release.")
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


if __name__ == "__main__":
    try:
        print(prepare_checkout(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()))
    except (OSError, ValueError, ET.ParseError, subprocess.CalledProcessError) as error:
        sys.exit(f"Could not create isolated Maven release preview: {error}")
