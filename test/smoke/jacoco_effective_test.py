import importlib.util
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

path = Path(__file__).resolve().parents[2] / 'libexec/makevn/common/jacoco_effective.py'
sys.path.insert(0, str(path.parent))
spec = importlib.util.spec_from_file_location('jacoco_effective', path)
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


class EffectiveModelTests(unittest.TestCase):
    def inspect(self, plugin, properties='', user_skip='false'):
        with tempfile.TemporaryDirectory() as directory:
            model = Path(directory) / 'model.xml'
            model.write_text(f'<project><artifactId>sample</artifactId><properties>{properties}</properties><build>{plugin}</build></project>')
            return module.classify(model, user_skip)[0]['status']

    def test_active_inactive_and_unresolved_bindings(self):
        template = '<plugins><plugin><groupId>org.jacoco</groupId><artifactId>jacoco-maven-plugin</artifactId><executions><execution>{}<goals><goal>prepare-agent</goal></goals></execution></executions></plugin></plugins>'
        self.assertEqual(self.inspect(template.format('')), 'configured')
        self.assertEqual(self.inspect(template.format(''), user_skip='true'), 'absent')
        self.assertEqual(self.inspect(template.format(''), user_skip=None), 'unknown')
        self.assertEqual(self.inspect(template.format(''), '<jacoco.skip>false</jacoco.skip>', user_skip=None), 'unknown')
        self.assertEqual(self.inspect(template.format('<configuration><skip>true</skip></configuration>'), user_skip='true'), 'absent')
        self.assertEqual(self.inspect(template.format('<configuration><skip>false</skip></configuration>'), user_skip='true'), 'unknown')
        self.assertEqual(self.inspect(template.format('').replace('org.jacoco', 'other.vendor')), 'unknown')
        self.assertEqual(self.inspect(template.format('').replace('prepare-agent', 'prepare-agent-integration')), 'unknown')
        self.assertEqual(self.inspect(template.format('<phase>none</phase>')), 'absent')
        self.assertEqual(self.inspect(template.format('<phase>verify</phase>')), 'unknown')
        self.assertEqual(self.inspect(template.format('<configuration><skip>${jacoco.skip}</skip></configuration>'), '<jacoco.skip>true</jacoco.skip>'), 'configured')
        self.assertEqual(self.inspect(template.format('<configuration><skip>true</skip></configuration>')), 'unknown')
        self.assertEqual(self.inspect(template.format('<configuration><skip>${unknown}</skip></configuration>')), 'unknown')
        self.assertEqual(self.inspect(template.format('<configuration><skip>${flag}</skip></configuration>'), '<flag>false</flag>'), 'unknown')
        self.assertEqual(self.inspect('<pluginManagement>' + template.format('') + '</pluginManagement>'), 'absent')

    def test_reactor_and_invalid_model(self):
        with tempfile.TemporaryDirectory() as directory:
            model = Path(directory) / 'model.xml'
            model.write_text('<projects><project><artifactId>a</artifactId></project><project><artifactId>b</artifactId></project></projects>')
            self.assertEqual([p['status'] for p in module.classify(model)], ['absent', 'absent'])
            model.write_text('<invalid/>')
            with self.assertRaises(ValueError):
                module.classify(model)


    def test_changed_class_matches_agent_and_aggregate_exclusions(self):
        with tempfile.TemporaryDirectory() as directory:
            repo = Path(directory).resolve()
            def git(*args):
                subprocess.run(['git', '-C', str(repo), *args], check=True, capture_output=True)

            git('init', '-q')
            git('-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.test',
                '-c', 'commit.gpgsign=false', 'commit', '--allow-empty', '-qm', 'Fixture')
            source_root = repo / 'boot/src/main/java'
            source = source_root / 'example/config/AppConfiguration.java'
            source.parent.mkdir(parents=True)
            source.touch()
            (source.parent / 'Missing.java').touch()
            (source.parent / 'Present.java').touch()
            boot = '<groupId>example</groupId><artifactId>boot</artifactId><version>1</version>'
            plugin = '<groupId>org.jacoco</groupId><artifactId>jacoco-maven-plugin</artifactId>'
            model = repo / 'model.xml'
            model.write_text(f'''<projects>
              <project>{boot}<build><sourceDirectory>{source_root}</sourceDirectory><plugins><plugin>{plugin}
                <configuration><excludes><exclude>never.*</exclude></excludes></configuration>
                <executions><execution><id>instrument</id><goals><goal>prepare-agent</goal></goals>
                  <configuration><excludes><exclude>example.config.*Configuration</exclude></excludes></configuration>
                </execution></executions>
              </plugin></plugins></build></project>
              <project><artifactId>aggregation</artifactId><dependencies><dependency>{boot}</dependency></dependencies>
                <build><plugins><plugin>{plugin}<executions>
                  <execution><id>aggregate</id><phase>verify</phase><goals><goal>report-aggregate</goal></goals>
                    <configuration><excludes><exclude>**/config/*Configuration.class</exclude></excludes></configuration>
                  </execution>
                  <execution><id>disabled</id><phase>none</phase><goals><goal>report-aggregate</goal></goals>
                    <configuration><excludes><exclude>**/*.class</exclude></excludes></configuration>
                  </execution>
                </executions></plugin></plugins></build></project>
            </projects>''')
            projects = module.effective_projects(model)
            report = repo / 'jacoco.xml'
            report.write_text(
                '<report name="aggregate"><group name="boot"><package name="example/config">'
                '<class name="example/config/Present"/>'
                '</package></group><group name="unrelated"><package name="example/config">'
                '<class name="example/config/AppConfiguration"/>'
                '</package></group></report>'
            )
            evidence = module.changed_exclusions(projects, repo, 'HEAD', 'false', report)
            self.assertEqual([
                (row['className'], row['status'], row['configuredExclusionGoals'])
                for row in evidence['reportEvidence']['sources']
            ], [
                ('example.config.AppConfiguration', 'absent_matches_report_exclusion',
                 ['prepare-agent', 'report-aggregate']),
                ('example.config.Missing', 'absent_no_known_report_exclusion', []),
                ('example.config.Present', 'present_in_report', []),
            ])
            report.write_text('<report><group name="unrelated"/></report>')
            evidence = module.changed_exclusions(projects, repo, 'HEAD', 'false', report)
            self.assertEqual({row['status'] for row in evidence['reportEvidence']['sources']},
                             {'module_not_identified'})
            result = module.changed_exclusions(projects, repo, 'HEAD', 'false')
            self.assertEqual(result['status'], 'matches')
            self.assertEqual(
                [(row['className'], row['module'], row['configuredIn'], row['goal'], row['pattern'])
                 for row in result['findings']],
                [('example.config.AppConfiguration', 'boot', 'boot', 'prepare-agent', 'example.config.*Configuration'),
                 ('example.config.AppConfiguration', 'boot', 'aggregation', 'report-aggregate',
                  '**/config/*Configuration.class')],
            )
            self.assertEqual(module.changed_exclusions(projects, repo, 'HEAD', 'true')['status'], 'no_matches')
            dependency = projects[1].find('dependencies/dependency')
            dependency.find('version').text = '[1.0,2.0)'
            projects[0].find('version').text = '1.5'
            result = module.changed_exclusions(projects, repo, 'HEAD', 'false')
            self.assertEqual(result['status'], 'unknown')
            self.assertEqual([row['goal'] for row in result['findings']], ['prepare-agent'])
            self.assertEqual([row['goal'] for row in result['unresolvedAggregateExclusions']], ['report-aggregate'])
            execution = projects[0].find('build/plugins/plugin/executions/execution')
            module.ET.SubElement(execution, 'phase').text = 'none'
            unresolved_only = module.changed_exclusions(projects, repo, 'HEAD', 'false')
            self.assertEqual(unresolved_only['status'], 'unknown')
            self.assertEqual(unresolved_only['findings'], [])
            module.ET.SubElement(dependency, 'scope').text = 'test'
            self.assertEqual(module.changed_exclusions(projects, repo, 'HEAD', 'false')['status'], 'no_matches')
            with self.assertRaises(subprocess.CalledProcessError):
                module.changed_exclusions(projects, repo, '--untrusted-ref', 'false')

    def test_changed_exclusions_are_not_applicable_without_repository_source_roots(self):
        with tempfile.TemporaryDirectory() as directory:
            repo = Path(directory).resolve()
            subprocess.run(['git', 'init', '-q', str(repo)], check=True)
            subprocess.run(['git', '-C', str(repo), '-c', 'user.name=Fixture', '-c',
                            'user.email=fixture@example.test', 'commit', '--allow-empty',
                            '-qm', 'Fixture'], check=True)
            model = repo / 'model.xml'
            model.write_text('<project><artifactId>pom-only</artifactId></project>')
            result = module.changed_exclusions(module.effective_projects(model), repo, 'HEAD', 'false')
            self.assertEqual(result['status'], 'not_applicable')
            self.assertEqual(result['findings'], [])


if __name__ == '__main__':
    unittest.main()
