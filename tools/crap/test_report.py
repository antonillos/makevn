#!/usr/bin/env python3
import json
import subprocess
import tempfile
import unittest
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2]
JAVA_REPORTER = ROOT / "libexec/makevn/crap/report.py"


class JavaCrapReportTests(unittest.TestCase):
    def test_java_report_rejects_partially_missing_coverage(self):
        with tempfile.TemporaryDirectory() as directory:
            tmp = Path(directory)
            payload = {
                "entries": [
                    {"file": "Measured.java", "method": "measured", "crap": 2.0},
                    {"file": "Missing.java", "method": "missing", "crap": None},
                ]
            }
            source = tmp / "java.json"
            source.write_text(json.dumps(payload))
            result = subprocess.run(
                [
                    "python3",
                    str(JAVA_REPORTER),
                    "--input",
                    str(source),
                    "--output-dir",
                    str(tmp / "out"),
                    "--max-warnings",
                    "0",
                ],
                text=True,
                capture_output=True,
                check=False,
            )

            self.assertEqual(result.returncode, 2)
            self.assertIn("1 Java method(s) without coverage", result.stderr)

    def test_java_report_explains_missing_coverage_against_jacoco_xml(self):
        with tempfile.TemporaryDirectory() as directory:
            tmp = Path(directory)
            source = tmp / "java.json"
            source.write_text(json.dumps({"entries": [
                {"class": "demo.Present", "method": "unmatched", "file": "Present.java", "line": 3, "crap": None},
                {"class": "demo.Absent", "method": "missing", "file": "Absent.java", "line": 7, "crap": None},
            ]}))
            xml = tmp / "jacoco.xml"
            xml.write_text('<report><package name="demo"><class name="demo/Present"/></package></report>')
            out = tmp / "out"
            result = subprocess.run(
                ["python3", str(JAVA_REPORTER), "--input", str(source), "--jacoco-xml", str(xml), "--output-dir", str(out)],
                text=True, capture_output=True, check=False,
            )
            self.assertEqual(result.returncode, 2)
            self.assertIn("1 method(s) in classes absent from JaCoCo XML; 1 method(s) not matched", result.stderr)
            gaps = (out / "coverage-gaps.txt").read_text()
            self.assertIn("demo.Absent#missing", gaps)
            self.assertIn("demo.Present#unmatched", gaps)
            self.assertIn("Check aggregate report module dependencies", gaps)

    def test_java_report_rejects_overlapping_jacoco_methods(self):
        with tempfile.TemporaryDirectory() as directory:
            tmp = Path(directory)
            method = {"file": "Example.java", "line": 8, "class": "Example", "method": "risk", "complexity": 3, "coverage_percent": 50, "crap": 4.125}
            for name in ("unit", "integration"):
                (tmp / f"{name}.json").write_text(json.dumps({"entries": [method]}))
            result = subprocess.run(
                ["python3", str(JAVA_REPORTER), "--input", str(tmp / "unit.json"), "--input", str(tmp / "integration.json"), "--output-dir", str(tmp / "out"), "--max-warnings", "0"],
                text=True, capture_output=True, check=False,
            )
            self.assertEqual(result.returncode, 2)
            self.assertIn("overlapping JaCoCo reports", result.stderr)
            self.assertFalse((tmp / "out/report.json").exists())


if __name__ == "__main__":
    unittest.main()
