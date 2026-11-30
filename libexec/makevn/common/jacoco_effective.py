"""Classify JaCoCo bindings in a Maven-generated effective model.

This inspects configuration only; it does not establish that a JVM ran the agent.
"""
import argparse
import json
from pathlib import Path
import re
import subprocess
import sys
import xml.etree.ElementTree as ET


def classify_project(project, user_skip=None, selected_execution=None):
    artifact = project.findtext('artifactId', '<unknown>')
    plugins = [p for p in project.findall('build/plugins/plugin')
               if p.findtext('artifactId') == 'jacoco-maven-plugin']
    if not plugins:
        return {'project': artifact, 'status': 'absent', 'reason': 'no active JaCoCo build plugin'}
    if len(plugins) != 1 or plugins[0].findtext('groupId') != 'org.jacoco':
        return {'project': artifact, 'status': 'unknown', 'reason': 'ambiguous JaCoCo plugin coordinates'}
    plugin = plugins[0]
    uncertain = False
    for execution in plugin.findall('executions/execution'):
        if selected_execution is not None and execution is not selected_execution:
            continue
        if 'prepare-agent' not in [(g.text or '').strip() for g in execution.findall('goals/goal')]:
            continue
        phase = (execution.findtext('phase') or '').strip()
        if phase == 'none':
            continue
        if phase and phase not in ('validate', 'initialize', 'generate-sources', 'process-sources', 'generate-resources', 'process-resources', 'compile', 'process-classes', 'generate-test-sources', 'process-test-sources', 'generate-test-resources', 'process-test-resources', 'test-compile', 'process-test-classes'):
            uncertain = True
            continue
        skip = execution.findtext('configuration/skip', plugin.findtext('configuration/skip'))
        if skip is None:
            skip = user_skip if user_skip is not None else '${jacoco.skip}'
        skip = skip.strip()
        match = re.fullmatch(r'\$\{([^}]+)\}', skip)
        if match:
            skip = user_skip if match[1] == 'jacoco.skip' and user_skip is not None else skip
        elif user_skip is not None and skip.lower() in ('true', 'false') and user_skip.lower() != skip.lower():
            uncertain = True
            continue
        if skip.lower() == 'false':
            return {'project': artifact, 'status': 'configured', 'reason': 'active prepare-agent execution',
                    'execution': execution.findtext('id', 'default'), 'phase': phase or 'initialize'}
        if skip.lower() != 'true':
            uncertain = True
    if any((g.text or '').strip() == 'prepare-agent-integration' for g in plugin.findall('executions/execution/goals/goal')):
        uncertain = True
    if uncertain:
        return {'project': artifact, 'status': 'unknown', 'reason': 'JaCoCo phase, scope or skip property is unresolved'}
    return {'project': artifact, 'status': 'absent', 'reason': 'no enabled prepare-agent execution'}


def effective_projects(path):
    root = ET.parse(path).getroot()
    for node in root.iter():
        node.tag = node.tag.rsplit('}', 1)[-1]
    projects = [root] if root.tag == 'project' else root.findall('project')
    if not projects:
        raise ValueError('effective model contains no Maven projects')
    return projects


def classify(path, user_skip=None):
    return [classify_project(project, user_skip) for project in effective_projects(path)]


def changed_sources(repo, base):
    def git(*args):
        return subprocess.check_output(['git', '-C', str(repo), *args], stderr=subprocess.DEVNULL)

    commit = git('rev-parse', '--verify', '--end-of-options', base + '^{commit}').strip().decode()
    root = Path(git('rev-parse', '--show-toplevel').decode().strip()).resolve()
    comparison = git('merge-base', commit, 'HEAD').strip().decode()
    changes = git('diff', '--no-ext-diff', '--name-only', '-z', '--diff-filter=ACMR', comparison, 'HEAD', '--')
    changes += git('diff', '--no-ext-diff', '--name-only', '-z', '--diff-filter=ACMR', 'HEAD', '--')
    changes += git('ls-files', '--others', '--exclude-standard', '-z')
    return sorted({root / name.decode(errors='surrogateescape') for name in changes.split(b'\0')
                   if name.endswith(b'.java') and not name.endswith((b'/package-info.java', b'/module-info.java'))})


def source_roots(projects, repo):
    for project in projects:
        source = project.findtext('build/sourceDirectory')
        if not source:
            continue
        path = Path(source)
        if path.is_absolute() and path.is_relative_to(repo):
            yield path, project


def coordinates(project):
    return project.findtext('groupId'), project.findtext('artifactId'), project.findtext('version')


def reports_owner(reporter, execution, plugin, owner):
    if reporter is owner:
        return setting(execution, plugin, 'includeCurrentProject') == 'true'
    owner_group, owner_artifact, owner_version = coordinates(owner)
    uncertain = False
    for dependency in reporter.findall('dependencies/dependency'):
        group, artifact, version = coordinates(dependency)
        if (group, artifact) != (owner_group, owner_artifact):
            continue
        if dependency.findtext('scope', 'compile') not in ('compile', 'runtime', 'provided'):
            continue
        if not version or version.startswith(('[', '(')) or '${' in version:
            uncertain = True
        elif version == owner_version:
            return True
    return None if uncertain else False


def setting(execution, plugin, name):
    path = 'configuration/' + name
    return execution.findtext(path, plugin.findtext(path))


def configured_excludes(execution, plugin):
    for owner in (execution, plugin):
        node = owner.find('configuration/excludes')
        if node is not None:
            patterns = [child.text or '' for child in node if child.tag == 'exclude']
            return patterns or [node.text or '']
    return []


def active_exclusions(projects, owner, user_skip):
    for project in projects:
        for plugin in project.findall('build/plugins/plugin'):
            if coordinates(plugin)[:2] != ('org.jacoco', 'jacoco-maven-plugin'):
                continue
            for execution in plugin.findall('executions/execution'):
                phase = execution.findtext('phase', '').strip()
                if phase == 'none':
                    continue
                for goal in ('prepare-agent', 'report-aggregate'):
                    if goal not in [g.text for g in execution.findall('goals/goal')]:
                        continue
                    membership = True
                    if goal == 'prepare-agent':
                        if project is not owner or classify_project(project, user_skip, execution)['status'] != 'configured':
                            continue
                    else:
                        membership = reports_owner(project, execution, plugin, owner)
                        if not phase or membership is False:
                            continue
                        skip = setting(execution, plugin, 'skip')
                        if (skip or user_skip or 'false').strip().lower() not in ('false', '${jacoco.skip}'):
                            continue
                        if user_skip is not None and user_skip.lower() != 'false':
                            continue
                    for exclude in configured_excludes(execution, plugin):
                        yield goal, project, execution, exclude.strip(), membership


def exclusion_match(pattern, binary_name, goal):
    if not re.fullmatch(r'[\w./$*?:-]+', pattern) or '${' in pattern:
        return False
    if goal == 'prepare-agent':
        for part in pattern.split(':'):
            regex = re.escape(part.replace('.', '/')).replace(r'\*', '.*').replace(r'\?', '.')
            if re.fullmatch(regex, binary_name):
                return True
        return False
    regex = re.escape(pattern)
    regex = regex.replace(r'\*\*/', '(?:.*/)?').replace(r'\*\*', '.*')
    regex = regex.replace(r'\*', '[^/]*').replace(r'\?', '[^/]')
    return re.fullmatch(regex, binary_name + '.class') is not None


def changed_exclusions(projects, repo, base, user_skip, report=None):
    roots = sorted(source_roots(projects, repo), key=lambda item: len(item[0].parts), reverse=True)
    if not roots:
        return {'status': 'not_applicable', 'reason': 'no effective production source directory in the repository', 'findings': []}
    findings = []
    unresolved = []
    candidates = []
    for source in changed_sources(repo, base):
        match = next(((root, owner) for root, owner in roots if source.is_relative_to(root)), None)
        if match is None or not source.is_file():
            continue
        root, owner = match
        binary = source.relative_to(root).with_suffix('').as_posix()
        relative_source = source.relative_to(repo).as_posix()
        candidates.append((relative_source, binary, owner))
        for goal, project, execution, pattern, membership in active_exclusions(projects, owner, user_skip):
            if exclusion_match(pattern, binary, goal):
                row = dict(source=relative_source, className=binary.replace('/', '.'),
                           module=owner.findtext('artifactId'), configuredIn=project.findtext('artifactId'),
                           goal=goal, execution=execution.findtext('id', 'default'), pattern=pattern)
                (unresolved if membership is None else findings).append(row)
    result = {'status': 'matches' if findings else 'no_matches', 'findings': findings,
              'scope': 'recognized exclusions for conventional Java class paths in the effective model'}
    if unresolved:
        result.update(status='unknown', reason='aggregate dependency version cannot be resolved by the preflight',
                      unresolvedAggregateExclusions=unresolved)
    if report is not None:
        from jacoco_report_evidence import source_evidence
        result['reportEvidence'] = source_evidence(
            candidates, report, findings, unresolved, {owner for _, owner in roots},
        )
    return result


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('model', type=Path)
    parser.add_argument('--repo', type=Path)
    parser.add_argument('--base')
    parser.add_argument('--jacoco-xml', type=Path)
    args, flags = parser.parse_known_args()
    try:
        overrides = [arg.partition('=')[2] if '=' in arg else 'true' for arg in flags
                     if arg == '-Djacoco.skip' or arg.startswith('-Djacoco.skip=')]
        user_skip = overrides[-1] if overrides else None
        projects = effective_projects(args.model)
        result = {'projects': [classify_project(project, user_skip) for project in projects],
                  'scope': 'effective model; agent execution not verified'}
        if args.base is not None:
            try:
                result['changedExclusions'] = changed_exclusions(
                    projects, args.repo.resolve(), args.base, user_skip, args.jacoco_xml,
                )
            except subprocess.CalledProcessError:
                result['changedExclusions'] = {'status': 'unknown', 'reason': 'could not compare the requested local Git base'}
                print(json.dumps(result))
                return 1
        print(json.dumps(result))
    except (OSError, ET.ParseError, ValueError, IndexError) as error:
        print(json.dumps({'projects': [], 'status': 'unknown', 'reason': str(error)}))
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
