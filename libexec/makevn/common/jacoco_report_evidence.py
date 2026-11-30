"""Compare changed class names with an explicitly selected JaCoCo XML report."""

from collections import defaultdict
import xml.etree.ElementTree as ET


def report_modules(path, owners):
    report = ET.parse(path).getroot()
    if report.tag != "report":
        raise ValueError("expected a JaCoCo XML report")
    groups = defaultdict(list)
    for group in report.iter("group"):
        groups[group.get("name")].append(group)
    labels = defaultdict(set)
    for owner in owners:
        for label in {owner.findtext("name"), owner.findtext("artifactId")} - {None, ""}:
            labels[label].add(owner)
    modules = {}
    for label, projects in labels.items():
        if len(projects) == 1 and len(groups.get(label, [])) == 1:
            owner, = projects
            modules.setdefault(owner, set()).add(groups[label][0])
    if not groups and len(owners) == 1:
        modules[next(iter(owners))] = {report}
    return {
        owner: {node.get("name") for node in next(iter(elements)).findall("package/class")}
        for owner, elements in modules.items() if len(elements) == 1
    }


def source_evidence(candidates, report, findings, unresolved, owners):
    classes_by_module = report_modules(report, owners)
    matches = defaultdict(set)
    for finding in findings:
        matches[finding["source"]].add(finding["goal"])
    uncertain = {finding["source"] for finding in unresolved}
    rows = []
    for source, binary, owner in candidates:
        classes = classes_by_module.get(owner)
        goals = matches[source]
        if classes is None:
            status = "module_not_identified"
        elif binary in classes:
            status = "present_in_report"
        elif "report-aggregate" in goals:
            status = "absent_matches_report_exclusion"
        elif source in uncertain:
            status = "absent_exclusion_unresolved"
        else:
            status = "absent_no_known_report_exclusion"
        rows.append({
            "source": source,
            "className": binary.replace("/", "."),
            "module": owner.findtext("artifactId"),
            "status": status,
            "configuredExclusionGoals": sorted(goals),
        })
    return {
        "scope": "supplied report and effective configuration; agent execution and report provenance are unverified",
        "sources": rows,
    }
