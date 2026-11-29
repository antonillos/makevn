"""Read bounded failure details from conventional Maven test artifacts."""

import json
import os
from pathlib import Path
import re
import sys
import xml.etree.ElementTree as ET

from test_run_evidence import report_groups


LIMIT = 10
MAX_REPORT_BYTES = 8 * 1024 * 1024


def bounded_text(value, limit):
    return "".join(ch if ch.isprintable() else " " for ch in value[:limit])


def failure_message(value, log):
    # Only publish text also present in the existing redacted Maven log.
    if isinstance(value, str) and value.strip():
        first = value.strip().splitlines()[0]
        if len(first) <= 4096 and first in log:
            return bounded_text(first, 320)
    return None


def junit_failures(path, log):
    with path.open("rb") as stream:
        suite = ET.fromstring(stream.read(MAX_REPORT_BYTES + 1))
    for case in suite.iter("testcase"):
        problem = case.find("failure")
        if problem is None:
            problem = case.find("error")
        if problem is None:
            continue
        name = case.get("classname", "")
        if not name or name not in log:
            continue
        method = case.get("name", "")
        frame = re.search(r"\bat " + re.escape(name) + r"\.[^\s(]+\(([^():]+\.java:\d+)\)",
                          problem.text or "")
        failure = dict(className=bounded_text(name, 256), methodName=bounded_text(method, 256),
                       type=bounded_text(problem.get("type", problem.tag), 256))
        if frame:
            failure["location"] = bounded_text(frame.group(1), 256)
        message = failure_message(problem.get("message"), log)
        if message:
            failure["message"] = message
        yield failure


def karate_failures(path, log):
    with path.open("rb") as stream:
        report = json.loads(stream.read(MAX_REPORT_BYTES + 1))
    yield from karate_scenarios(report, log)


def karate_event_failures(path, log):
    with path.open("rb") as stream:
        for line in stream:
            try:
                event = json.loads(line)
            except ValueError:
                continue
            if isinstance(event, dict) and event.get("type") == "FEATURE_EXIT":
                yield from karate_scenarios(event.get("data"), log)


def karate_scenarios(report, log):
    if not isinstance(report, dict):
        return
    feature = report.get("relativePath")
    scenarios = report.get("scenarioResults")
    if not isinstance(feature, str) or not feature.endswith(".feature") or not isinstance(scenarios, list):
        return
    if feature not in log:
        return
    for scenario in scenarios:
        if not isinstance(scenario, dict) or scenario.get("failed") is not True:
            continue
        name, line = scenario.get("name"), scenario.get("line")
        if not isinstance(name, str) or type(line) is not int or line < 1:
            continue
        failure = dict(scenario=bounded_text(name, 256), location=f"{bounded_text(feature, 256)}:{line}",
                       type="KarateScenarioFailure")
        message = failure_message(scenario.get("error"), log)
        if message:
            failure["message"] = message
        yield failure


def report_paths(root, karate):
    for module, directory in report_groups(root, ""):
        target = module / "target"
        if karate and directory == "surefire-reports":
            reports = target / "karate-reports"
            yield from ((path, karate_failures) for path in reports.glob("*.karate-json.txt"))
            for parent in (target, reports):
                yield parent / "karate-json" / "karate-events.jsonl", karate_event_failures
        yield from ((path, junit_failures) for path in (target / directory).glob("TEST-*.xml"))


def collect(root, started, log_path, karate):
    with log_path.open("rb") as stream:
        stream.seek(max(0, os.fstat(stream.fileno()).st_size - MAX_REPORT_BYTES))
        log = stream.read(MAX_REPORT_BYTES).decode(errors="replace")
    entries = []
    for path, parse in report_paths(root, karate):
        try:
            if path.is_symlink() or not path.is_file() or not path.resolve().is_relative_to(root):
                continue
            stat = path.stat()
            if stat.st_mtime_ns < started or stat.st_size > MAX_REPORT_BYTES:
                continue
            for failure in parse(path, log):
                if len(entries) == LIMIT:
                    return dict(failedTests=entries, failedTestsTruncated=True)
                entries.append(failure)
        except (OSError, ValueError, ET.ParseError, RecursionError):
            continue
    return dict(failedTests=entries, failedTestsTruncated=False)


if __name__ == "__main__":
    base, start, log, command, output = sys.argv[1:]
    result = collect(Path(base).resolve(), int(start), Path(log), command == "karate-test")
    if result["failedTests"]:
        Path(output).write_text(json.dumps(result), encoding="utf-8")
