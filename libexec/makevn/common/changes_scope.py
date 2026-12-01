"""Conservative, static reactor selection; never execute repository code."""
import pathlib
import subprocess
import sys
import json
import os
import tempfile
import xml.etree.ElementTree as ET

from reactor_impact import ExhaustiveScopeRequired, automatic_resource_rules, leaf_bump_owners, shared_resource_owners, reactor_consumers


def parse(text):
    root = ET.fromstring(text)
    for node in root.iter():
        node.tag = node.tag.rsplit("}", 1)[-1]
    return root


def property_bumps(old, new):
    """Only root property-text changes are eligible for narrow selection."""
    before, after = old.find("properties"), new.find("properties")
    if before is None or after is None:
        return None
    changed = set()
    if [n.tag for n in before] != [n.tag for n in after]:
        return None
    for left, right in zip(before, after):
        if left.text != right.text:
            changed.add(left.tag)
            left.text = right.text
    # Ignore formatting, not XML structure, attributes or any other values.
    for root in (old, new):
        for node in root.iter():
            if node.text is not None:
                node.text = node.text.strip()
            node.tail = None
    return changed if ET.tostring(old) == ET.tostring(new) else None


def bump_consumers(base, previous, current):
    changed = property_bumps(previous, current)
    if not changed or any(not key.endswith("version") for key in changed):
        return None
    if not any("${" + key + "}" in (node.text or "") for key in changed for node in current.iter()):
        return inherited_version_consumers(base, current, changed)
    managed = {}
    for dependency in current.findall("./dependencyManagement/dependencies/dependency"):
        version = dependency.findtext("version", "")
        if version in {"${" + key + "}" for key in changed}:
            if version[2:-1] in managed:
                return None
            managed[version[2:-1]] = (dependency.findtext("groupId"), dependency.findtext("artifactId"))
    # Plugins, profile properties, indirection and unclassified bumps fall back.
    references = [node.text for node in current.iter() if node.text and "${" in node.text]
    if any(references.count("${" + key + "}") != 1 for key in changed):
        return None
    if set(managed) != changed:
        return None
    consumers = set()
    for pom in base.rglob("pom.xml"):
        if "target" in pom.relative_to(base).parts or pom == base / "pom.xml":
            continue
        root = parse(pom.read_text())
        if any(root.find("./properties/" + key) is not None for key in changed):
            return None
        # Narrowing assumes an immediate local parent; deeper inheritance is unknown.
        dependencies = root.findall("./dependencies/dependency")
        for dependency in root.findall(".//dependency"):
            coordinate = (dependency.findtext("groupId"), dependency.findtext("artifactId"))
            if coordinate in managed.values() and dependency not in dependencies:
                return None
        for dependency in dependencies:
            coordinate = (dependency.findtext("groupId"), dependency.findtext("artifactId"))
            if coordinate in managed.values():
                if root.findtext("./parent/artifactId") != current.findtext("artifactId"):
                    return None
                consumers.add(pom.parent.relative_to(base).as_posix())
    return consumers or None


def declared_modules(base, current):
    """Resolve only literal unconditional modules in the local reactor graph."""
    base = base.resolve()
    pending, seen = [(base, current)], {base.resolve()}
    modules = set()
    while pending:
        directory, root = pending.pop()
        if root.findall('./profiles/profile/modules/module'):
            return None
        for node in root.findall('./modules/module'):
            name = (node.text or '').strip()
            owner = (directory / name).resolve()
            if not name or '${' in name or not owner.is_relative_to(base) or owner in seen:
                return None
            seen.add(owner)
            pom = owner / 'pom.xml'
            if not pom.is_file():
                return None
            modules.add(owner.relative_to(base).as_posix())
            pending.append((owner, parse(pom.read_text())))
    return modules


def inherited_version_consumers(base, current, changed):
    """Accept parent properties used only as direct child dependency versions."""
    tokens = {"${" + key + "}" for key in changed}
    reactor = declared_modules(base, current)
    if reactor is None:
        return None
    if any(token in value for node in current.iter() for value in node.attrib.values() for token in tokens):
        return None
    consumers, used = set(), set()
    for pom in base.rglob("pom.xml"):
        if "target" in pom.relative_to(base).parts or pom == base / "pom.xml":
            continue
        root = parse(pom.read_text())
        if any(root.find("./properties/" + key) is not None for key in changed):
            return None
        versions = root.findall("./dependencies/dependency/version")
        references = [node for node in root.iter()
                      if any(token in (node.text or "") or
                             any(token in value for value in node.attrib.values())
                             for token in tokens)]
        if not references:
            continue
        if pom.parent.relative_to(base).as_posix() not in reactor:
            return None  # Matching examples/standalone POMs are not -pl projects.
        parent = root.find("parent")
        if (parent is None or parent.findtext("artifactId") != current.findtext("artifactId") or
                (pom.parent / parent.findtext("relativePath", "../pom.xml")).resolve() != (base / "pom.xml").resolve()):
            return None
        if any(node not in versions or node.text not in tokens or node.attrib for node in references):
            return None  # Profiles, plugins and interpolation are not understood.
        used.update(node.text for node in references)
        consumers.add(pom.parent.relative_to(base).as_posix())
    return consumers if used == tokens and consumers else None


def non_verification_path(path):
    """Documentation and Git ignore rules outside source/build inputs."""
    documentation_suffixes = {'.md', '.rst', '.adoc', '.asciidoc'}
    # Antora uses docs/src/modules/...; that src is not a Maven source tree.
    if path.startswith('docs/') and pathlib.Path(path).suffix.lower() in documentation_suffixes:
        return True
    if '/src/' in path or path.startswith(('src/', '.mvn/')):
        return False
    return pathlib.Path(path).suffix.lower() in documentation_suffixes or path.startswith('docs/') or pathlib.Path(path).name in {'LICENSE', 'NOTICE', 'README.txt', '.gitignore'}


def selection(repo, base, reference, paths):
    repo, base = repo.resolve(), base.resolve()
    modules = set()
    for path in paths:
        absolute = repo / path
        if not path or non_verification_path(path):
            continue
        if not absolute.is_relative_to(base):
            return "."
        relative = absolute.relative_to(base).as_posix()
        if relative.startswith("src/"):
            if not relative.startswith("src/test/resources/"):
                return "."
            reactor = declared_modules(base, parse((base / "pom.xml").read_text()))
            if reactor is None:
                return "."
            owners = shared_resource_owners(repo, base, reactor, absolute, parse)
            if not owners:
                raise ExhaustiveScopeRequired("Cannot derive a safe shared-resource scope for " + path + "; root/reactor impact is ambiguous; use --exhaustive")
            modules.update(owners)
        elif "/src/" in relative:
            modules.add(relative.split("/src/", 1)[0])
        elif pathlib.Path(relative).name == "pom.xml":
            old = subprocess.run(["git", "-C", str(repo), "show", reference + ":" + path],
                                 capture_output=True, text=True, check=True).stdout
            current = parse(absolute.read_text())
            if absolute == base / "pom.xml":
                consumers = bump_consumers(base, parse(old), current)
            else:
                reactor = declared_modules(base, parse((base / "pom.xml").read_text()))
                if reactor is None:
                    return "."
                changed = property_bumps(parse(old), parse(absolute.read_text()))
                consumers = leaf_bump_owners(repo, base, absolute.parent.relative_to(base).as_posix(),
                    current, changed, reactor, parse)
            if consumers is None:
                return "."
            modules.update(consumers)
        else:
            return "."  # Unclassified files may alter the whole build.
    return ",".join(sorted(modules))


def changed_tests_plan(repo, base, _reference, paths):
    """Select explicitly changed tests in conventional Java Maven modules."""
    import re
    from selected_test_reports import is_integration

    reactor = declared_modules(base, parse((base / "pom.xml").read_text()))
    if reactor is None:
        raise ExhaustiveScopeRequired("Changed tests require a statically declared Maven reactor; use --exhaustive")
    tests = {}
    for path in sorted(set(filter(None, paths))):
        source = repo / path
        if not source.is_relative_to(base) or not source.is_file():
            continue
        if not source.resolve().is_relative_to(base):
            raise ValueError(f"test source {path} resolves outside the Maven project")
        relative = "/" + source.relative_to(base).as_posix()
        owner, marker, filename = relative.partition("/src/test/java/")
        if not marker or not filename.endswith(".java"):
            continue
        owner = owner.lstrip("/") or "."
        name = filename[:-5].replace("/", ".")
        simple = name.rsplit(".", 1)[-1]
        if not (is_integration(base, name) or simple.startswith("Test") or
                simple.endswith(("Test", "Tests", "TestCase"))):
            continue
        if owner != "." and owner not in reactor:
            raise ValueError(f"test owner {owner} is not in the statically declared Maven reactor")
        if not all(re.fullmatch(r"(?:[^\W\d]|\$)[\w$]*", part) for part in name.split(".")):
            raise ValueError(f"cannot express {path} as a Maven class selector")
        tests.setdefault(owner, set()).add(name)
    for name in set().union(*tests.values()):
        candidate = name.replace(".", "/") + ".java"
        for owner in reactor | {"."}:
            if name not in tests.get(owner, ()) and (base / owner / "src/test/java" / candidate).is_file():
                raise ValueError(f"{name} also exists in unselected module {owner}")
    return "\n".join(f"{owner}\t{','.join(sorted(names))}" for owner, names in sorted(tests.items()))


def focused_plan(repo, base, reference, paths):
    """Full suites for production/POM owners, changed tests in other owners."""
    repo, base = repo.resolve(), base.resolve()
    paths = [path for path in paths if path]
    from impact_explanation import emit
    emit('comparison ' + reference, ['changed input: ' + path for path in paths])
    root_pom = base / "pom.xml"
    test_paths = {path for path in paths if "/src/test/java/" in f"/{path}"}
    root_sources = set()
    if root_pom.is_file() and declared_modules(base, parse(root_pom.read_text())) == set():
        root_sources = {path for path in paths if path not in test_paths and (repo / path).is_relative_to(base)
                        and (repo / path).relative_to(base).as_posix().startswith("src/")}
    production = [path for path in paths if path not in test_paths and path not in root_sources]
    full = selection(repo, base, reference, production)
    if full == ".":
        blockers = [path for path in production if selection(repo, base, reference, [path]) == "."]
        raise ExhaustiveScopeRequired("Unknown or root-level impact in " + ", ".join(blockers) + "; use --exhaustive")
    suites = set(filter(None, full.split(",")))
    if root_sources:
        suites.add(".")
    tests = {}
    for path in paths:
        if path in root_sources or path not in test_paths:
            continue
        absolute = repo / path
        if not absolute.is_relative_to(base):
            continue
        relative = absolute.relative_to(base).as_posix()
        if relative.startswith("src/test/java/"):
            owner, name = ".", relative[len("src/test/java/"):]
        else:
            owner, name = relative.split("/src/test/java/", 1)
        if not absolute.is_file() or not name.endswith(("Test.java", "IT.java", "Tests.java", "TestCase.java")):
            suites.add(owner)  # Helpers/deletions require the owner's entire suite.
        else:
            tests.setdefault(owner, set()).add(name[:-5].replace("/", "."))
    reactor = declared_modules(base, parse(root_pom.read_text())) if root_pom.is_file() else set()
    shared_suites = set()
    if reactor:
        for path in production:
            if (repo / path).is_relative_to(base / 'src/test/resources'):
                shared_suites.update(shared_resource_owners(repo, base, reactor, repo / path, parse))
    source_owners = {(repo / path).relative_to(base).as_posix().split('/src/', 1)[0]
                     for path in paths if path and not non_verification_path(path)
                     and (repo / path).is_relative_to(base)
                     and '/src/' in (repo / path).relative_to(base).as_posix()}
    if reactor and source_owners and reactor - suites:
        try:
            for owner in source_owners:
                consumers = reactor_consumers(base, reactor, owner, parse)
                suites.update(consumers - {owner})
        except (OSError, ValueError, ET.ParseError) as error:
            raise ExhaustiveScopeRequired('Unresolved reactor consumers: ' + str(error) + '; use --exhaustive') from error
    records, impact_cache = [], {}
    from progressive_impact import narrow, report_fallbacks
    for owner in sorted(suites | tests.keys()):
        if not (base / owner / "pom.xml").is_file():
            raise ExhaustiveScopeRequired("No owner POM for " + owner + "; use --exhaustive")
        chosen = None
        if owner in suites and owner not in shared_suites and os.environ.get('MAKEVN_TEST_IMPACT_CAPTURE') != 'true':
            chosen = narrow(repo, base, owner, paths, tests.get(owner, set()), reference, impact_cache)
        if not chosen:
            reasons = [reason for reason, affected_owners in impact_cache.get('fallbacks', {}).items() if owner in affected_owners]
            if owner in shared_suites:
                reasons.append('shared test resources affect complete owner suites')
            if os.environ.get('MAKEVN_TEST_IMPACT_CAPTURE') == 'true':
                reasons.append('explicit impact capture requires complete suites')
            emit(owner, reasons or ['complete affected owner suite' if owner in suites else 'explicit changed test classes'])
        records.append(owner + "\t" + (",".join(sorted(chosen)) if chosen else
                       "*" if owner in suites else ",".join(sorted(tests[owner]))))
    report_fallbacks(impact_cache)
    return "\n".join(records)


def verification_plan(repo, base, reference, paths):
    plan = focused_plan(repo, base, reference, paths)
    reactor = declared_modules(base, parse((base / 'pom.xml').read_text()))
    if not reactor or not plan:
        return plan
    from impact_explanation import emit
    emit('reactor', ['effective verification runs complete affected and upstream dependency module suites with -am; class-level candidates do not narrow reactor execution'])
    owners = {line.split('\t')[0] for line in plan.splitlines()}
    if reactor <= owners:
        return '\n'.join(owner + '\t*' for owner in sorted(owners))
    upstream = {owner for owner in reactor
                if reactor_consumers(base, reactor, owner, parse) & owners}
    return '\n'.join(owner + '\t*' for owner in sorted(owners | upstream))


def write_generated_impact(repo, base, destination):
    """Inspectable state only: planning never trusts or reads this snapshot."""
    data = {'version': 1, 'origin': 'generated', 'scope': 'Maven module suites only; external/E2E and global gates not evaluated',
            'mavenBase': str(base), 'strategy': 'unavailable', 'modules': []}
    rules = []
    try:
        reactor = declared_modules(base, parse((base / 'pom.xml').read_text()))
        rules = automatic_resource_rules(repo, base, reactor, parse) if reactor is not None else []
        if rules:
            data.update(strategy='all-reactor-suites', modules=sorted(reactor), sharedResourcePath=str(rules[0][0]))
    except (OSError, ValueError, ET.ParseError) as error:
        data['reason'] = str(error)
    if destination.name != 'impact.json' or destination.parent.resolve() != (repo / '.makevn').resolve() or (repo / '.makevn').is_symlink() or destination.is_symlink():
        raise ValueError('Refusing linked or nonlocal impact state')
    destination = repo / '.makevn/impact.json'
    destination.parent.mkdir(parents=True, exist_ok=True)
    fd, name = tempfile.mkstemp(prefix='impact.', dir=destination.parent)
    try:
        with os.fdopen(fd, 'w') as output:
            json.dump(data, output, indent=2)
            output.write('\n')
        os.replace(name, destination)
    finally:
        if os.path.exists(name):
            os.unlink(name)
    print('generated .makevn/impact.json; shared-root test resources use ' +
          ('all declared reactor suites when no narrower scope is proven' if rules else 'exhaustive when root/reactor scope is ambiguous') +
          '; Maven only, external/E2E and global gates not evaluated')


if __name__ == "__main__":
    focused = "--focused-plan" in sys.argv or "--selected-plan" in sys.argv
    try:
        if "--impact-state" in sys.argv:
            write_generated_impact(pathlib.Path(sys.argv[1]).resolve(), pathlib.Path(sys.argv[2]).resolve(),
                                   pathlib.Path(sys.argv[sys.argv.index("--impact-state") + 1]))
            sys.exit(0)
        planner = verification_plan if focused else selection
        if "--selected-plan" in sys.argv:
            planner = focused_plan
        if "--changed-tests-plan" in sys.argv:
            planner = changed_tests_plan
        print(planner(pathlib.Path(sys.argv[1]).resolve(), pathlib.Path(sys.argv[2]).resolve(),
                      sys.argv[3], sys.stdin.read().splitlines()))
    except ExhaustiveScopeRequired as error:
        if focused or "--changed-tests-plan" in sys.argv:
            print("Focused scope unavailable: " + str(error), file=sys.stderr)
            sys.exit(3)
        print(".")
    except (OSError, ValueError, ET.ParseError, subprocess.CalledProcessError) as error:
        if focused or "--impact-state" in sys.argv or "--changed-tests-plan" in sys.argv:
            print("Cannot safely focus verification: " + str(error), file=sys.stderr)
            sys.exit(2)
        # Unknown model/deletion must not silently omit verification.
        print(".")
