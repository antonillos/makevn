"""Verify that release previews isolate Git and preserve Maven goal configuration."""

import importlib.util
import shutil
import subprocess
import tempfile
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path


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

    def test_refuses_to_preview_a_different_revision_from_the_working_tree(self):
        (self.base / "pom.xml").write_text(POM + "\n")
        with self.assertRaisesRegex(ValueError, "Commit tracked changes"):
            release.prepare_checkout(self.repo, self.base)


if __name__ == "__main__":
    unittest.main()
