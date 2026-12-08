"""Complete doctor setup through real MCP stdio, with no TTY or Maven execution."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from unittest.mock import patch

from mcp_client import request

server = sys.argv[1]


def call(repo, name, error=False, **arguments):
    response = request(server, {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                               "params": {"name": name, "arguments": {"repo": str(repo), **arguments}}})
    result = response["result"]
    assert result["isError"] is error, response
    assert json.loads(result["content"][0]["text"]) == result["structuredContent"]
    return result["structuredContent"]


def configure(repo, doctor, answers, error=False):
    return call(repo, "doctor_configure", error=error,
                setupToken=doctor["interactive_setup"]["setupToken"], answers=answers)


def questions(doctor):
    return {item["id"]: item for item in doctor["interactive_setup"]["questions"]}


with tempfile.TemporaryDirectory(prefix="makevn-doctor-chat-") as directory:
    repo = Path(directory)
    (repo / "pom.xml").write_text('<project><modelVersion>4.0.0</modelVersion><groupId>x</groupId>'
                                  '<artifactId>app</artifactId><version>1</version><dependencies><dependency>'
                                  '<groupId>org.testcontainers</groupId><artifactId>testcontainers</artifactId>'
                                  '<version>1</version></dependency><dependency><groupId>org.springframework.boot</groupId>'
                                  '<artifactId>spring-boot-starter-web</artifactId></dependency></dependencies></project>')
    source = repo / "src/main/java/Application.java"
    source.parent.mkdir(parents=True)
    source.write_text("public class Application { public static void main(String[] args) {} }")
    for candidate in ["boot-a", "boot-b", "e2e/a", "e2e/b"]:
        compose = repo / candidate / "docker-compose.yml"
        compose.parent.mkdir(parents=True)
        compose.write_text("services: {}\n")
    workflows = repo / ".github/workflows"
    workflows.mkdir(parents=True)
    for name, profiles in [("karate-a", "local"), ("karate-b", "standalone")]:
        (workflows / f"{name}.yml").write_text(
            f"jobs:\n  karate:\n    env:\n      SPRING_PROFILES_ACTIVE: {profiles}\n"
            "      LOCAL_CONTAINERS: TRUE\n    steps:\n      - run: ./mvnw verify\n")
    for variable in ["SPRING_PROFILES_ACTIVE", "LOCAL_CONTAINERS", "MAKEVN_KARATE_APP_PROFILES"]:
        os.environ.pop(variable, None)
    # Keep the JDK candidates machine-neutral: an empty candidate list.
    with patch.dict(os.environ, {"MAKEVN_JDK_CANDIDATE_BASES": str(repo / "no-jdks"),
                                 "JAVA_HOME": ""}):
        initial = call(repo, "doctor")
        assert initial["suggested_next_step"]["next"] == "makevn init", initial
        configure(repo, initial, {"local_containers": True}, error=True)
        assert not (repo / ".makevn/config").exists()
        call(repo, "init")
        doctor = call(repo, "doctor")
        health_question = questions(doctor)["app_health_url"]
        assert "locally started application" in health_question["prompt"], health_question
        config = repo / ".makevn/config"
        config.write_text(config.read_text() + '# Keep user settings\nCUSTOM_SETTING="preserved"\n')
        doctor = call(repo, "doctor")
        available = questions(doctor)
        assert set(available) - {"use_mvnd"} == {"boot_compose", "e2e_compose", "app_health_url",
                                                "local_containers", "karate_app_profiles"}, doctor
        assert doctor["interactive_setup"]["requires_tty"] is False
        assert "configuration is pending" in doctor["message"]
        composite = call(repo, "composite_run", error=True, **{"fail-fast": False},
                         steps=[{"tool": "doctor"}, {"tool": "doctor"}])
        workflow = composite["untrustedData"]["workflow"]
        assert workflow["setupPending"] is True
        assert workflow["executedSteps"] == 1
        assert questions(workflow["steps"][0]) == available
        assert workflow["steps"][0]["interactive_setup"]["setupToken"] == doctor["interactive_setup"]["setupToken"]
        assert "ask the user" in composite["nextSuggestion"]
        with patch.dict(os.environ, {"SPRING_PROFILES_ACTIVE": "", "LOCAL_CONTAINERS": ""}):
            overridden = questions(call(repo, "doctor"))
            assert "local_containers" not in overridden and "karate_app_profiles" not in overridden
        before = config.read_bytes()
        for answers in [{"local_containers": True, "app_health_url": "bad"},
                        {"unknown": "x"}, {"boot_compose": "/no/such/file"}]:
            invalid = configure(repo, doctor, answers, error=True)
            assert config.read_bytes() == before
            assert questions(invalid) == available
            assert "errorCode" not in invalid
            assert invalid["interactive_setup"]["setupToken"] == doctor["interactive_setup"]["setupToken"]
        # Even a still-valid choice needs reconfirmation when the offered set changes.
        added = repo / "boot-c/docker-compose.yml"
        added.parent.mkdir()
        added.write_text("services: {}\n")
        stale = configure(repo, doctor, {"boot_compose": available["boot_compose"]["options"][0]}, error=True)
        assert len(questions(stale)["boot_compose"]["options"]) == 4
        assert config.read_bytes() == before
        assert stale["errorCode"] == "STALE_SETUP_TOKEN"
        assert stale["exitCode"] == 2
        assert stale["interactive_setup"]["setupToken"] is None
        assert stale["suggested_next_step"]["tool"] == "doctor"
        assert stale["suggested_next_step"]["arguments"] == {"repo": str(repo.resolve())}
        assert "same worktree" in stale["nextSuggestion"]
        doctor = call(repo, "doctor")
        partial = configure(repo, doctor, {"local_containers": False})
        assert "local_containers" not in questions(partial)
        assert partial["interactive_setup"]["required"] is True
        assert "app_health_url" in questions(partial)
        before = config.read_bytes()
        config.write_bytes(before + b"# changed during chat\n")
        stale = configure(repo, partial, {"app_health_url": "http://localhost/health"}, error=True)
        assert config.read_bytes() == before + b"# changed during chat\n"
        assert stale["errorCode"] == "STALE_SETUP_TOKEN"
        assert stale["interactive_setup"]["setupToken"] is None
        refreshed = call(repo, "doctor")
        available = questions(refreshed)
        assert available == questions(partial)
        special_url = "http://localhost/health?value='$(touch${IFS}SENTINEL)`id`&ok=yes"
        answers = {"boot_compose": available["boot_compose"]["options"][0],
                   "e2e_compose": available["e2e_compose"]["options"][1],
                   "app_health_url": special_url, "karate_app_profiles": "standalone,local"}
        if "use_mvnd" in available:
            answers["use_mvnd"] = False
        completed = configure(repo, refreshed, answers)
        assert completed["interactive_setup"]["status"] == "ready", completed
        assert completed["interactive_setup"]["required"] is False
        assert questions(completed) == {}
        assert questions(call(repo, "doctor")) == {}
        assert not (repo / "SENTINEL").exists()
        assert 'CUSTOM_SETTING="preserved"' in config.read_text()
        result = subprocess.run(["bash", "-c", 'source "$1"; printf "%s" "$MAKEVN_APP_HEALTH_URL"',
                                 "bash", str(config)], cwd=repo, text=True, capture_output=True, check=True)
        assert result.stdout == special_url

        before = config.read_bytes()
        configure(repo, completed, {"kafka_bootstrap_servers": "localhost:99999"}, error=True)
        assert config.read_bytes() == before
        scoped = configure(repo, completed, {
            "compose_project_scope": "worktree",
            "kafka_bootstrap_servers": "localhost:19092",
        })
        assert questions(scoped) == {}
        assert scoped["compose_project_scope"] == "worktree", scoped
        assert "MAKEVN_KAFKA_BOOTSTRAP_SERVERS=localhost:19092" in config.read_text()
        assert configure(repo, completed, {"compose_project_scope": "compose"},
                         error=True)["errorCode"] == "STALE_SETUP_TOKEN"
        restored = configure(repo, scoped, {"compose_project_scope": "compose",
                                            "kafka_bootstrap_servers": ""})
        assert restored["compose_project_scope"] == "compose", restored

        config.write_text("\n".join(line for line in config.read_text().splitlines()
                                      if not line.startswith("MAKEVN_KARATE_APP_PROFILES=")) + "\n")
        second_workflow = workflows / "karate-b.yml"
        ambiguous_workflow = second_workflow.read_text()
        second_workflow.unlink()
        automatic = call(repo, "doctor")
        profiles = questions(automatic)["karate_app_profiles"]
        assert profiles["suggestedValue"] == "local", profiles
        assert profiles["options"] == ["@auto"], profiles
        confirmed = configure(repo, automatic, {"karate_app_profiles": "@auto"})
        assert "karate_app_profiles" not in questions(confirmed)
        assert "MAKEVN_KARATE_APP_PROFILES=@auto" in config.read_text()
        second_workflow.write_text(ambiguous_workflow)
        assert questions(call(repo, "doctor"))["karate_app_profiles"]["options"] == []

with tempfile.TemporaryDirectory(prefix="makevn-doctor-unsupported-") as directory:
    repo = Path(directory)
    doctor = call(repo, "doctor")
    assert questions(doctor) == {}
    configure(repo, doctor, {"local_containers": True}, error=True)
    assert not (repo / ".makevn/config").exists()

with tempfile.TemporaryDirectory(prefix="makevn-doctor-jdk-") as directory:
    repo = Path(directory) / "repo"
    repo.mkdir()
    (repo / "pom.xml").write_text(
        '<project><build><plugins><plugin><artifactId>maven-enforcer-plugin</artifactId>'
        '<executions><execution><goals><goal>enforce</goal></goals><configuration><rules>'
        '<requireJavaVersion><version>[125,127)</version></requireJavaVersion>'
        '</rules></configuration></execution></executions></plugin></plugins></build></project>')
    candidates = Path(directory) / "jdks"
    homes = [candidates / version for version in ("125", "126")]
    for home in homes:
        executable = home / "bin/java"
        executable.parent.mkdir(parents=True)
        executable.write_text(f'#!/bin/sh\necho \'openjdk version "{home.name}"\' >&2\n')
        executable.chmod(0o755)
    with patch.dict(os.environ, {"MAKEVN_JDK_CANDIDATE_BASES": str(candidates), "JAVA_HOME": ""}):
        call(repo, "doctor")
        call(repo, "init")
        doctor = call(repo, "doctor")
        assert "code_java_home" in questions(doctor), doctor
        choice = questions(doctor)["code_java_home"]
        assert set(choice["options"]) == set(map(str, homes)), doctor
        assert choice["suggestedValue"] == str(homes[0]), choice
        assert 'openjdk version "125"' in choice["prompt"], choice
        config = repo / ".makevn/config"
        before = config.read_bytes()
        configure(repo, doctor, {"code_java_home": "/not-an-offered-jdk"}, error=True)
        assert config.read_bytes() == before
        answers = {"code_java_home": str(homes[1])}
        if "use_mvnd" in questions(doctor):
            answers["use_mvnd"] = False
        completed = configure(repo, doctor, answers)
        assert completed["interactive_setup"]["required"] is False, completed
        assert completed["interactive_setup"]["status"] == "ready", completed
        assert str(homes[1]) in config.read_text()
        config.write_bytes(before)
        for home in homes:
            (home / "bin/java").unlink()
        missing = call(repo, "doctor")
        assert missing["exitCode"] == 0, missing
        assert "no usable JDK" in missing["nextSuggestion"], missing
        assert "No usable JDK" in missing["untrustedData"]["output"], missing

with tempfile.TemporaryDirectory(prefix="makevn-doctor-console-") as directory:
    repo = Path(directory)
    (repo / "pom.xml").write_text('<project><modelVersion>4.0.0</modelVersion><groupId>x</groupId>'
                                  '<artifactId>library</artifactId><version>1</version></project>')
    source = repo / "src/main/java/Console.java"
    source.parent.mkdir(parents=True)
    source.write_text('public class Console { public static void main(String[] args) { System.out.println("info"); } }')
    call(repo, "init")
    doctor = call(repo, "doctor")
    assert "app_health_url" not in questions(doctor), doctor
    assert "HTTP readiness" not in doctor["untrustedData"]["output"], doctor
    config = repo / ".makevn/config"
    config.write_text(config.read_text() + '\nMAKEVN_APP_HEALTH_URL="http://localhost:18080/custom"\n')
    configured = call(repo, "doctor")
    assert "app_health_url" not in questions(configured), configured
    assert 'MAKEVN_APP_HEALTH_URL="http://localhost:18080/custom"' in config.read_text()

with tempfile.TemporaryDirectory(prefix="makevn-doctor-mvnd-") as directory:
    root = Path(directory)
    mvnd = root / "bin/mvnd"
    mvnd.parent.mkdir()
    mvnd.write_text("#!/bin/sh\nexit 0\n")
    mvnd.chmod(0o755)
    with patch.dict(os.environ, {"PATH": f"{mvnd.parent}{os.pathsep}{os.environ['PATH']}"}):
        for name, enabled in [("unpinned", None), ("decline", False), ("wrapper", True)]:
            repo = root / name
            repo.mkdir()
            (repo / "pom.xml").write_text("<project/>")
            if name == "wrapper":
                properties = repo / ".mvn/wrapper/maven-wrapper.properties"
                properties.parent.mkdir(parents=True)
                properties.write_text("distributionUrl=https://example.test/apache-maven-3.9.11-bin.zip\n")
                wrapper = repo / "mvnw"
                wrapper.write_text("#!/bin/sh\nexit 0\n")
                wrapper.chmod(0o755)
            if name == "decline":
                (repo / ".tool-versions").write_text("maven 3.9.11\n")
            call(repo, "init")
            doctor = call(repo, "doctor")
            if enabled is None:
                assert "use_mvnd" not in questions(doctor), doctor
                assert doctor["mvnd"]["executor"] == "mvnd", doctor
                continue
            assert questions(doctor)["use_mvnd"]["options"] == [True, False], doctor
            assert doctor["mvnd"]["executor"] == "maven", doctor
            completed = configure(repo, doctor, {"use_mvnd": enabled})
            assert completed["mvnd"]["executor"] == ("mvnd" if enabled else "maven"), completed
            assert "use_mvnd" not in questions(completed), completed
            setting = "TRUE" if enabled else "FALSE"
            assert f"MAKEVN_USE_MVND={setting}" in (repo / ".makevn/config").read_text()
            assert "use_mvnd" not in questions(call(repo, "doctor"))

print("Doctor chat configuration MCP tests passed")
