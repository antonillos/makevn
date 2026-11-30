"""Regression test for read-only tag discovery through the CLI backend."""

from pathlib import Path
import subprocess
import sys
import tempfile

from mcp_client import request


ROOT = Path(__file__).resolve().parents[2]


def discover(repo, *extra):
    return subprocess.run(
        ["bash", str(ROOT / "libexec/makevn/backend.sh"), "karate-test",
         "--repo", str(repo), "--list-tags", *extra],
        capture_output=True, text=True, timeout=10,
    )


with tempfile.TemporaryDirectory(prefix="makevn-karate-tags-") as temporary:
    repo = Path(temporary)
    missing = discover(repo)
    assert missing.returncode and "No Karate Maven project detected" in missing.stderr, missing
    karate = repo / "e2e/karate"
    features = karate / "src/test/resources"
    features.mkdir(parents=True)
    (karate / "pom.xml").write_text("<project/>")
    empty = discover(repo)
    assert empty.returncode == 0 and "No literal Karate tags found." in empty.stdout, empty
    (features / "login.feature").write_text(
        '# @comment\n@smoke @api.v2\nFeature: Login\n'
        '@smoke @setup=seed @team:billing @lock=*\nScenario: Create a user\n'
        '  * text body =\n    """\n    @payload\n    """\n'
        '  * match body == "@not-a-tag"\n',
        encoding="utf-8-sig",
    )
    (features / "second.feature").write_text("@smoke @billing-test\nFeature: Billing\n")
    (karate / "target").mkdir()
    (karate / "target/stale.feature").write_text("@stale\nFeature: Generated\n")
    (repo / "unrelated.feature").write_text("@outside\nFeature: Outside Karate\n")
    (features / "outside.feature").symlink_to(repo / "unrelated.feature")
    result = discover(repo)
    assert result.returncode == 0, result
    assert result.stdout.splitlines() == [
        "@api.v2", "@billing-test", "@lock=*", "@setup=seed", "@smoke", "@team:billing",
    ], result
    combined = discover(repo, "--tag", "@smoke")
    assert combined.returncode and "Unknown karate-test option: --list-tags" in combined.stderr, combined
    (features / "many.feature").write_text(
        " ".join(f"@extra{i:03}" for i in range(105)) + "\nFeature: Many tags\n"
    )
    bounded = discover(repo)
    assert bounded.returncode == 0, bounded
    assert len(bounded.stdout.splitlines()) == 101, bounded
    assert bounded.stdout.splitlines()[-1] == "Showing 100 of 111 Karate tags.", bounded
    if len(sys.argv) > 1:
        result = request(sys.argv[1], {
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {
                "name": "karate_test",
                "arguments": {"repo": str(repo), "list-tags": True},
            },
        })["result"]
        assert not result["isError"], result
        output = result["structuredContent"]["untrustedData"]["output"]
        inventory = [line for line in output.splitlines() if line.startswith(("@", "Showing "))]
        assert inventory == bounded.stdout.splitlines(), result
