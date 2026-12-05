"""Verify that release previews isolate Git and preserve Maven goal configuration."""

import importlib.util
import os
import shutil
import subprocess
import tempfile
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path
from unittest.mock import patch


SCRIPT = Path(__file__).resolve().parents[2] / "libexec/makevn/common/release_dry_run.py"
SPEC = importlib.util.spec_from_file_location("release_dry_run", SCRIPT)
release = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(release)

POM = """<project xmlns="http://maven.apache.org/POM/4.0.0">
  <modelVersion>4.0.0</modelVersion>
  <scm><developerConnection>scm:git:https://example.invalid/repo</developerConnection></scm>
  <build><pluginManagement><plugins><plugin>
    <groupId>org.apache.maven.plugins</groupId>
    <artifactId>maven-release-plugin</artifactId>
    <configuration>
      <releaseStrategyId>GithubReleaseStrategy</releaseStrategyId>
      <preparationGoals>verify</preparationGoals>
      <completionGoals>validate</completionGoals>
    </configuration>
    <executions><execution><id>default-cli</id><configuration>
      <releaseStrategyId>RemoteReleaseStrategy</releaseStrategyId>
    </configuration></execution></executions>
  </plugin></plugins></pluginManagement></build>
  <profiles><profile><id>release</id><activation><activeByDefault>true</activeByDefault></activation>
    <build><plugins><plugin>
      <artifactId>maven-release-plugin</artifactId>
      <executions><execution><id>default-cli</id><configuration>
        <releaseStrategyId>ProfileReleaseStrategy</releaseStrategyId>
        <dryRun>false</dryRun>
      </configuration></execution></executions>
    </plugin></plugins></build>
  </profile></profiles>
</project>"""
NS = {"m": "http://maven.apache.org/POM/4.0.0"}


class ReleaseDryRunTest(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.repo = Path(temporary.name).resolve()
        self.base = self.repo / "code"
        self.base.mkdir()
        (self.base / "pom.xml").write_text(POM)
        release.git(self.repo, "init", "--quiet")
        release.git(self.repo, "add", "code/pom.xml")
        release.git(self.repo, "-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                    "-c", "commit.gpgsign=false", "commit", "--quiet", "-m", "Add Maven project")

    def test_isolated_checkout_overrides_release_execution_and_keeps_project_goals(self):
        (self.repo / ".makevn").mkdir()
        (self.repo / ".makevn/config").write_text('MAKEVN_CODE_JAVA_HOME="/example/jdk"\n')
        checkout = release.prepare_checkout(self.repo, self.base)
        self.addCleanup(shutil.rmtree, checkout.parent)
        pom = ET.parse(checkout / "code/pom.xml")
        plugin = pom.find("m:build/m:plugins/m:plugin", NS)
        self.assertEqual([element.tag for element in plugin][:2],
                         [f"{{{NS['m']}}}groupId", f"{{{NS['m']}}}artifactId"])
        scm = pom.find("m:scm", NS)
        self.assertEqual([element.tag for element in scm][:2],
                         [f"{{{NS['m']}}}connection", f"{{{NS['m']}}}developerConnection"])
        config = plugin.find("m:executions/m:execution/m:configuration", NS)
        self.assertEqual(config.findtext("m:releaseStrategyId", namespaces=NS), "default")
        self.assertEqual(config.findtext("m:dryRun", namespaces=NS), "true")
        self.assertEqual(config.findtext("m:resume", namespaces=NS), "false")
        self.assertEqual(config.findtext("m:pushChanges", namespaces=NS), "false")
        profile = pom.find("m:profiles/m:profile/m:build/m:plugins/m:plugin", NS)
        profile_config = profile.find("m:executions/m:execution/m:configuration", NS)
        self.assertEqual(profile_config.findtext("m:releaseStrategyId", namespaces=NS), "default")
        self.assertEqual(profile_config.findtext("m:dryRun", namespaces=NS), "true")
        self.assertEqual((checkout / ".makevn/config").read_text(),
                         (self.repo / ".makevn/config").read_text())
        self.assertEqual(pom.findtext("m:scm/m:developerConnection", namespaces=NS),
                         "scm:git:" + checkout.as_uri())
        managed = pom.find("m:build/m:pluginManagement/m:plugins/m:plugin/m:configuration", NS)
        self.assertEqual(managed.findtext("m:preparationGoals", namespaces=NS), "verify")
        self.assertEqual(managed.findtext("m:completionGoals", namespaces=NS), "validate")
        self.assertEqual(release.git(checkout, "remote"), "")
        self.assertEqual(release.git(checkout, "status", "--porcelain"), "")
        self.assertEqual(release.git(checkout, "rev-parse", "HEAD"), release.git(self.repo, "rev-parse", "HEAD"))
        self.assertEqual((self.base / "pom.xml").read_text(), POM)

    def test_summary_lists_actual_previews_and_observed_release_goals(self):
        karate = self.repo / "e2e/karate"
        karate.mkdir(parents=True)
        (karate / "pom.xml").write_text("<project><version>1.0-SNAPSHOT</version></project>")
        release.git(self.repo, "add", "e2e/karate/pom.xml")
        release.git(self.repo, "-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                    "-c", "commit.gpgsign=false", "commit", "--quiet", "-m", "Add Karate POM")
        checkout = release.prepare_checkout(self.repo, self.base)
        self.addCleanup(shutil.rmtree, checkout.parent)
        base = checkout / "code"
        (base / "pom.xml.tag").write_text("<project><version>1.0</version></project>")
        (base / "pom.xml.next").write_text("<project><version>1.1-SNAPSHOT</version></project>")
        log = checkout / ".makevn/logs/release-prepare-dry-run.log"
        log.parent.mkdir(parents=True)
        log.write_text(
            "[INFO] 10/17 prepare:run-preparation-goals dry-run\n"
            "[INFO] Executing goals 'validate'...\n"
            "[INFO] 12/17 prepare:scm-tag dry-run\n"
            "[INFO]   with label 'project-1.0'\n"
            "[INFO] 15/17 prepare:run-completion-goals dry-run\n"
            "[INFO] Executing goals 'versions:set scm:add'...\n"
        )

        summary = release.summarize_preview(checkout, base)

        self.assertEqual(summary["tag"], "project-1.0")
        self.assertEqual(summary["releaseVersion"], "1.0")
        self.assertEqual(summary["developmentVersion"], "1.1-SNAPSHOT")
        self.assertEqual(summary["preparationGoals"], "validate")
        self.assertEqual(summary["completionGoals"], "versions:set scm:add")
        self.assertEqual(summary["previews"][0]["release"]["path"], "code/pom.xml.tag")
        self.assertEqual(summary["pomsWithoutPreviews"],
                         [{"pom": "e2e/karate/pom.xml", "version": "1.0-SNAPSHOT"}])

    def test_release_invocation_passes_profile_flags_before_safety_flags(self):
        state = self.repo / ".makevn"
        state.mkdir()
        (state / "profile.env").write_text(
            "MAKEVN_PROFILE_MAVEN_CLI_FLAGS='-nsu -Prelease-checks'\n"
            "MAKEVN_PROFILE_MAVEN_PROP_FLAGS='-Dproject.flag=required -DdryRun=false'\n"
        )
        backend = SCRIPT.parent.parent
        command = r"""
source "$1/common.sh"
source "$1/commands/maven.sh"
makevn_run_logged_in_context() {
  local preview="$1"
  printf 'argument:%s\n' "${@:7}"
  mkdir -p "$preview/.makevn/logs"
  : > "$preview/.makevn/logs/release-prepare-dry-run.log"
}
cmd_release_prepare_dry_run "$2"
"""
        result = subprocess.run(["bash", "-c", command, "test", str(backend), str(self.repo)],
                                capture_output=True, text=True, check=True)
        preview = next(line.split(": ", 1)[1] for line in result.stdout.splitlines()
                       if line.startswith("Isolated release preview and logs: "))
        self.addCleanup(shutil.rmtree, Path(preview).parent)
        arguments = [line.partition(":")[2] for line in result.stdout.splitlines()
                     if line.startswith("argument:")]
        self.assertEqual(arguments[1:5], ["-nsu", "-Prelease-checks", "-Dproject.flag=required", "-DdryRun=false"])
        self.assertEqual(arguments[5:8], ["-f", str(Path(preview) / "code/pom.xml"), "release:prepare"])
        self.assertEqual(arguments[-4:], ["--batch-mode", "-Dresume=false", "-DdryRun=true", "-DpushChanges=false"])

    def test_refuses_to_preview_a_different_revision_from_the_working_tree(self):
        (self.base / "pom.xml").write_text(POM + "\n")
        preflight = self.repo / "preflight"
        with patch.dict(os.environ, {"MAKEVN_MCP_RELEASE_PREFLIGHT_OUT": str(preflight)}), \
                self.assertRaisesRegex(ValueError, "Commit tracked changes") as raised:
            release.prepare_checkout(self.repo, self.base)
        self.assertIn(" M code/pom.xml", str(raised.exception))
        self.assertEqual(preflight.read_text(), "dirty-worktree")


    def test_dirty_worktree_lists_index_and_worktree_changes_with_quoted_paths(self):
        release.git(self.repo, "mv", "code/pom.xml", "code/new\nname.xml")
        (self.base / "new\nname.xml").write_text(POM + "\n")
        (self.base / "untracked.xml").touch()
        with self.assertRaises(ValueError) as raised:
            release.prepare_checkout(self.repo, self.base)
        self.assertIn(r'RM code/pom.xml -> "code/new\nname.xml"', str(raised.exception))
        self.assertNotIn("untracked.xml", str(raised.exception))

    def test_dirty_worktree_limits_status_entries_and_path_length(self):
        for index in range(12):
            path = f"{index:02d}-" + "x" * 210
            (self.repo / path).touch()
            release.git(self.repo, "add", path)
        with self.assertRaises(ValueError) as raised:
            release.prepare_checkout(self.repo, self.base)
        rows = str(raised.exception).splitlines()[2:]
        self.assertEqual(len(rows), 11)
        self.assertTrue(all(row.startswith("  A  ") and row.endswith("...") for row in rows[:-1]))
        self.assertTrue(all(len(row) <= 205 for row in rows[:-1]))
        self.assertEqual(rows[-1], "  ... 2 more status entries")


if __name__ == "__main__":
    unittest.main()
