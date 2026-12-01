import re
import subprocess
from pathlib import Path


def single_top_level_type(source):
    """Decline exclusion when filename-based bytecode association is incomplete."""
    if '\\u' in source:
        return False  # Java Unicode escapes can hide declaration keywords/braces.
    stripped = re.sub(r'//[^\n]*|/\*[\s\S]*?\*/|"""[\s\S]*?"""|"(?:\\.|[^"\\])*"|\'(?:\\.|[^\'\\])*\'', '', source)
    depth, declarations = 0, 0
    for token in re.findall(r'[A-Za-z_$][\w$]*|[{}]', stripped):
        if token == '{':
            depth += 1
        elif token == '}':
            depth -= 1
        elif depth == 0 and token in {'class', 'interface', 'enum', 'record'}:
            declarations += 1
    return depth == 0 and declarations == 1


def non_executable_sources(paths, repo_root, state, javap):
    """Only verified snapshot bytecode can prove a source has no method code."""
    if not state:
        return set()
    from scoped_coverage import load
    manifest = load(repo_root, Path(state))
    ignored = set()
    if paths and not javap:
        raise ValueError('javap is required to classify changed sources absent from the analyzer')
    for path in paths:
        if path not in manifest['sources']:
            continue
        if not single_top_level_type((repo_root / path).read_text()):
            continue
        source_path = path.lstrip('/')
        if source_path.startswith('src/main/java/'):
            stem = source_path[len('src/main/java/'):-5]
        else:
            stem = source_path.split('/src/main/java/', 1)[1][:-5]
        compiled = Path(manifest['classes']) / (stem + '.class')
        if not compiled.is_file():
            continue
        # javap -c prints Code: for constructors, default/static methods and
        # initializers too. An abstract declaration alone is not measurable.
        bytecode = [compiled, *compiled.parent.glob(compiled.stem + '$*.class')]
        outputs = [subprocess.run([javap, '-c', '-p', str(item)], check=True,
                                  capture_output=True, text=True).stdout for item in bytecode]
        if all('{' in output and '}' in output and 'Code:' not in output for output in outputs):
            ignored.add(path)
    return ignored
