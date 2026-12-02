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

    # Changed-tag discovery against the comparison base: only the changed feature's
    # tags come back, without Maven or Docker.
    def changed_tags(*extra):
        return subprocess.run(
            ["bash", str(ROOT / "libexec/makevn/backend.sh"), "karate-test",
             "--repo", str(repo), "--changed-tags", *extra],
            capture_output=True, text=True, timeout=30,
        )

    subprocess.run(["git", "init", "-q", "-b", "develop", str(repo)], check=True)
    git = ["git", "-C", str(repo)]
    subprocess.run([*git, "config", "user.email", "test@example.invalid"], check=True)
    subprocess.run([*git, "config", "user.name", "Test"], check=True)
    (repo / ".gitignore").write_text("target/\n")
    (features / "untouched.feature").write_text(
        "@untouched-tag\nFeature: Untouched\n", encoding="utf-8-sig")
    subprocess.run([*git, "add", "-A"], check=True)
    subprocess.run([*git, "commit", "-qm", "baseline"], check=True)
    subprocess.run([*git, "checkout", "-qb", "feature"], check=True)
    (features / "login.feature").write_text(
        "@changed-tag @smoke\nFeature: Login\n", encoding="utf-8-sig")
    uncommitted = changed_tags()
    assert uncommitted.returncode == 0, uncommitted
    assert "@changed-tag" in uncommitted.stdout.splitlines(), uncommitted
    assert "@untouched-tag" not in uncommitted.stdout.splitlines(), uncommitted
    staged_file = features / "staged café.feature"
    staged_file.write_text("@staged\nFeature: Staged\n")
    subprocess.run([*git, "add", str(staged_file)], check=True)
    untracked_file = features / "untracked.feature"
    untracked_file.write_text("@untracked\nFeature: Untracked\n")
    changed = changed_tags()
    assert changed.returncode == 0, changed
    assert changed.stdout.splitlines() == ["@changed-tag", "@smoke", "@staged", "@untracked"], changed
    subprocess.run([*git, "rm", "--cached", str(staged_file)], check=True)
    staged_file.unlink()
    untracked_file.unlink()
    subprocess.run([*git, "add", "-A"], check=True)
    subprocess.run([*git, "commit", "-qm", "change login"], check=True)
    committed = changed_tags()
    assert committed.returncode == 0, committed
    assert committed.stdout.splitlines() == ["@changed-tag", "@smoke"], committed
    combined_changed = changed_tags("--tag", "@smoke")
    assert combined_changed.returncode and "Unknown karate-test option: --changed-tags" in combined_changed.stderr, combined_changed

    (features / "many.feature").write_text(
        " ".join(f"@extra{i:03}" for i in range(105)) + "\nFeature: Many tags\n"
    )
    bounded = discover(repo)
    assert bounded.returncode == 0, bounded
    assert len(bounded.stdout.splitlines()) == 101, bounded
    assert bounded.stdout.splitlines()[-1] == "Showing 100 of 109 Karate tags.", bounded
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
        result = request(sys.argv[1], {
            "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {
                "name": "karate_test",
                "arguments": {"repo": str(repo), "changed-tags": True},
            },
        })["result"]
        assert not result["isError"], result
        output = result["structuredContent"]["untrustedData"]["output"]
        assert "@changed-tag" in output.splitlines(), result
        assert "@untouched-tag" not in output.splitlines(), result
