import contextlib
import io
import pathlib
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "libexec/makevn/common"))
import test_run_evidence


class TestRunEvidenceTests(unittest.TestCase):
    def summarize(self, xml, selector):
        with tempfile.TemporaryDirectory() as directory:
            module = pathlib.Path(directory)
            report = module / "target/surefire-reports/TEST-example.xml"
            report.parent.mkdir(parents=True)
            report.write_text(xml)
            output, errors = io.StringIO(), io.StringIO()
            with contextlib.redirect_stdout(output), contextlib.redirect_stderr(errors):
                result = test_run_evidence.summarize(module, "surefire-reports", 0, selector)
            return result, output.getvalue(), errors.getvalue()

    def test_nested_suites_and_subset_use_full_header_counts(self):
        xml = ('<testsuites tests="3" skipped="1"><testsuite tests="3" skipped="1">'
               '<testcase classname="a.First" name="one"/>'
               '<testcase classname="a.First$Nested" name="two"><skipped/></testcase>'
               '<testcase classname="a.Other" name="three"/>'
               '</testsuite></testsuites>')
        result, output, errors = self.summarize(xml, "a.First")
        self.assertTrue(result[0])
        self.assertIn("1 executed, 0 failed, 1 skipped", output)
        self.assertIn("Executed classes: a.First", output)
        self.assertIn("Skipped classes: a.First$Nested", output)
        self.assertEqual(errors, "")
        _, output, errors = self.summarize(xml, "a.First#one")
        self.assertIn("1 executed, 0 failed, 0 skipped", output)
        self.assertEqual(errors, "")

    def test_long_and_invalid_header_counts_are_safe(self):
        long_count = "9" * 5000
        xml = (f'<testsuite tests="{long_count}" failures="sensitive-value">'
               '<testcase classname="a.First" name="one"/></testsuite>')
        result, output, errors = self.summarize(xml, "a.First")
        self.assertTrue(result[0])
        self.assertIn("1 executed", output)
        self.assertIn("tests=<large decimal>, cases=1", errors)
        self.assertIn("failures=<invalid>, cases=0", errors)
        self.assertNotIn(long_count, errors)
        self.assertNotIn("sensitive-value", errors)

        _, _, errors = self.summarize(
            f'<testsuite tests="{"0" * 5000}1"><testcase classname="a.First"/></testsuite>',
            "a.First",
        )
        self.assertEqual(errors, "")

    def test_header_discrepancy_and_skipped_batch_evidence(self):
        xml = ('<testsuite tests="3" skipped="0"><testcase classname="a.First" name="one"/>'
               '<testcase classname="a.Second" name="two"><skipped/></testcase></testsuite>')
        result, output, errors = self.summarize(xml, "a.First,a.Second")
        self.assertFalse(result[0])
        self.assertIn("Skipped classes: a.Second", output)
        self.assertIn("tests=3, cases=2", errors)
        self.assertIn("skipped=0, cases=1", errors)
        self.assertIn("Missing batch evidence: a.Second", errors)


if __name__ == "__main__":
    unittest.main()
