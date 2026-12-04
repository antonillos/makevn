from io import BytesIO
import json
import os
from pathlib import Path
import sys
import tempfile
import time
import unittest
from unittest.mock import Mock

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "libexec/makevn/common"))
from test_failure_report import collect, junit_failures, karate_failures


class FailureReportTest(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name).resolve()
        (self.root / "pom.xml").touch()
        self.log = self.root / "maven.log"
        self.log.write_text(
            "example.ExampleTest.find(ExampleTest.java:46)\nexample.ExampleTest.other\n"
            "AssertionError: Expected size: 1 but was: 2\nusers.feature:12 Search\n"
        )
        self.started = time.time_ns()

    def report(self, relative, content, module=""):
        path = self.root / module / "target" / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content)
        return path

    def test_fresh_failures_include_location_and_log_confirmed_message(self):
        self.report("failsafe-reports/TEST-example.xml", """<testsuite>
          <testcase classname="example.ExampleTest" name="find">
            <failure type="AssertionError" message="Expected size: 1 but was: 2">
              at example.ExampleTest.find(ExampleTest.java:46)
            </failure>
          </testcase>
          <testcase classname="example.ExampleTest" name="other">
            <error message="not published in the log"/>
          </testcase>
        </testsuite>""")
        result = collect(self.root, self.started, self.log, False)
        first, second = result["failedTests"]
        self.assertEqual(first["location"], "ExampleTest.java:46")
        self.assertEqual(first["methodName"], "find")
        self.assertEqual(first["type"], "AssertionError")
        self.assertEqual(first["message"], "Expected size: 1 but was: 2")
        self.assertEqual(second["methodName"], "other")
        self.assertNotIn("message", second)

    def test_report_fields_cannot_reintroduce_values_redacted_from_maven_log(self):
        secret = "fixture-secret-123"
        log = "example.ExampleTest.fails[1] token=[REDACTED]\nusers.feature:12 Search [REDACTED]\n"
        xml = f"""<testsuite>
          <testcase classname="example.ExampleTest" name="fails[1] token={secret}">
            <failure type="{secret}" message="token={secret}">
              at example.ExampleTest.fails({secret}.java:46)
            </failure>
          </testcase>
        </testsuite>"""
        karate = json.dumps({
            "relativePath": "users.feature",
            "scenarioResults": [{"name": f"Search {secret}", "failed": True, "line": 12,
                                 "error": secret}],
        })
        xml_report = Mock()
        xml_report.open.return_value = BytesIO(xml.encode("utf-8"))
        karate_report = Mock()
        karate_report.open.return_value = BytesIO(karate.encode("utf-8"))
        failures = [*junit_failures(xml_report, log),
                    *(failure for _, failure in karate_failures(karate_report, log))]
        self.assertNotIn(secret, json.dumps(failures))
        self.assertCountEqual(failures, [
            {"type": "failure", "className": "example.ExampleTest"},
            {"type": "KarateScenarioFailure", "location": "users.feature:12"},
        ])

    def test_ignores_old_unrelated_and_malformed_reports_and_caps_output(self):
        case = '<testcase classname="example.ExampleTest" name="case"><failure/></testcase>'
        stale = self.report("surefire-reports/TEST-stale.xml", f"<testsuite>{case}</testsuite>")
        os.utime(stale, ns=(self.started - 1, self.started - 1))
        self.report("surefire-reports/TEST-unrelated.xml", f"<testsuite>{case.replace('ExampleTest', 'Other')}</testsuite>")
        self.report("surefire-reports/TEST-malformed.xml", "<testsuite")
        self.assertEqual(collect(self.root, self.started, self.log, False)["failedTests"], [])
        self.report("surefire-reports/TEST-many.xml", f"<testsuite>{case * 11}</testsuite>")
        result = collect(self.root, self.started, self.log, False)
        self.assertEqual(len(result["failedTests"]), 10)
        self.assertTrue(result["failedTestsTruncated"])

    def test_karate_reports_scenario_name_and_location(self):
        self.report("karate-reports/users.karate-json.txt", json.dumps({
            "relativePath": "users.feature",
            "scenarioResults": [{"name": "Search", "failed": True, "line": 12},
                                {"name": "Health", "failed": False, "line": 20}],
        }))
        self.assertEqual(collect(self.root, self.started, self.log, True)["failedTests"], [
            {"scenario": "Search", "location": "users.feature:12", "type": "KarateScenarioFailure"},
        ])

    def test_karate_merges_duplicate_scenarios_and_preserves_safe_timeout(self):
        message = "condition not met within 60000ms"
        with self.log.open("a") as log:
            log.write(message + "\n")
        report = {"relativePath": "users.feature", "scenarioResults": [
            {"name": "Search", "failed": True, "line": 12},
        ]}
        self.report("karate-reports/users.karate-json.txt", json.dumps(report))
        report["scenarioResults"][0]["error"] = "value=[PRIVATE]\n" + message
        self.report("karate-reports/users.json", json.dumps(report))
        self.report("karate-reports/karate-json/karate-events.jsonl",
                    json.dumps({"type": "FEATURE_EXIT", "data": report}) + "\n")
        self.assertEqual(collect(self.root, self.started, self.log, True), {
            "failedTests": [{"scenario": "Search", "location": "users.feature:12",
                             "type": "KarateScenarioFailure", "message": message}],
            "failedTestsTruncated": False,
        })

    def test_karate_keeps_identical_scenarios_from_distinct_modules(self):
        messages = {"first": "first module failure", "second": "second module failure"}
        with self.log.open("a") as log:
            log.write("\n".join(messages.values()) + "\n")
        for module, message in messages.items():
            (self.root / module).mkdir()
            (self.root / module / "pom.xml").touch()
            report = {"relativePath": "users.feature", "scenarioResults": [
                {"name": "Search", "failed": True, "line": 12, "error": message},
            ]}
            self.report("karate-reports/users.json", json.dumps(report), module)
            self.report("karate-json/karate-events.jsonl",
                        json.dumps({"type": "FEATURE_EXIT", "data": report}) + "\n", module)

        result = collect(self.root, self.started, self.log, True)
        self.assertCountEqual([failure["message"] for failure in result["failedTests"]],
                              messages.values())
        self.assertFalse(result["failedTestsTruncated"])

    def test_karate_jsonl_reads_feature_exit_events(self):
        event = {"type": "FEATURE_EXIT", "data": {
            "relativePath": "users.feature",
            "scenarioResults": [{"name": "Search", "failed": True, "line": 12}],
        }}
        self.report("karate-reports/karate-json/karate-events.jsonl",
                    '{"type":"SUITE_EXIT"}\n' + json.dumps(event) + '\n')
        result = collect(self.root, self.started, self.log, True)
        self.assertEqual(result["failedTests"][0]["location"], "users.feature:12")


if __name__ == "__main__":
    unittest.main()
