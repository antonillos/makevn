"""Structured doctor questions and atomic persistence shared with CLI prompts."""

from contextlib import contextmanager
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import shlex
import sys
import tempfile

from kafka_preflight import parse_endpoints


SETTINGS = {
    "code_java_home": "MAKEVN_CODE_JAVA_HOME",
    "use_mvnd": "MAKEVN_USE_MVND",
    "boot_compose": "MAKEVN_COMPOSE_FILE",
    "e2e_compose": "MAKEVN_E2E_COMPOSE_FILE",
    "local_containers": "MAKEVN_LOCAL_CONTAINERS",
    "app_health_url": "MAKEVN_APP_HEALTH_URL",
    "karate_app_profiles": "MAKEVN_KARATE_APP_PROFILES",
    "compose_project_scope": "MAKEVN_COMPOSE_PROJECT_SCOPE",
    "compose_env_file": "MAKEVN_COMPOSE_ENV_FILE",
    "kafka_bootstrap_servers": "MAKEVN_KAFKA_BOOTSTRAP_SERVERS",
}


class StaleSetupToken(ValueError):
    """The configuration changed since the setup questions were collected."""


def valid_health_url(value):
    return re.fullmatch(r"https?://[^\s]+", value) is not None


def valid_profiles(value):
    return re.fullmatch(r"[A-Za-z0-9_.-]+(?:,[A-Za-z0-9_.-]+)*", value) is not None


@contextmanager
def config_lock(path):
    # Lock a stable sidecar: replacing config changes its inode.
    with path.with_name(".config.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        yield


def write_config(path, updates, original=None):
    """Replace only answered settings; never evaluate or interpolate user input."""
    with config_lock(path):
        _replace_config(path, updates, original)


def _replace_config(path, updates, original):
    original = path.read_bytes() if original is None else original
    lines = original.decode().splitlines(keepends=True)
    pattern = re.compile(r"^(?:" + "|".join(map(re.escape, updates)) + r")=")
    content = "".join(line for line in lines if not pattern.match(line))
    if content and not content.endswith("\n"):
        content += "\n"
    content += "".join(f"{key}={shlex.quote(value)}\n" for key, value in updates.items())
    fd, name = tempfile.mkstemp(prefix=".config-", dir=path.parent)
    try:
        with os.fdopen(fd, "w") as output:
            output.write(content)
        os.chmod(name, path.stat().st_mode & 0o777)
        if path.read_bytes() != original:
            raise StaleSetupToken("Configuration changed; run doctor and ask the updated questions.")
        os.replace(name, path)
    finally:
        if os.path.exists(name):
            os.unlink(name)


def setup_token(repo, questions, config):
    data = json.dumps([str(repo.resolve()), questions], sort_keys=True).encode()
    return hashlib.sha256(data + b"\0" + config).hexdigest()


def question(identifier, prompt, kind, options=None, suggested=None):
    return {"id": identifier, "prompt": prompt, "type": kind,
            "options": options or [], "suggestedValue": suggested}


def collect_questions(arguments):
    repo, boot, e2e, health, profiles, local_pending, health_pending, profiles_pending = arguments[:8]
    java_homes, java_recommended = arguments[8:10] if len(arguments) > 8 else ("", "")
    java_details = arguments[10] if len(arguments) > 10 else ""
    questions = []
    for identifier, label, candidates in [
        ("boot_compose", "boot tests", boot), ("e2e_compose", "Karate E2E", e2e)
    ]:
        if candidates:
            questions.append(question(identifier, f"Which Docker Compose file should {label} use? Select a candidate, none, or an absolute path to an existing file.",
                                      "choice", candidates.splitlines() + ["none"]))
    if local_pending == "true":
        questions.append(question("local_containers", "Use LOCAL_CONTAINERS=TRUE by default for tests?",
                                  "boolean", [True, False]))
    if health_pending == "true":
        questions.append(question("app_health_url", "What HTTP health URL should MakeVN use to check "
                                  "the locally started application? Confirm the suggested URL or enter "
                                  "the correct one. A suggested URL is unverified. You can also specify "
                                  "only the port or path to change.", "string", suggested=health))
    if profiles_pending == "true":
        ambiguous = arguments[13:14] in ([], ["ambiguous"])
        prompt = ("Which literal comma-separated Spring profiles should the Karate application use? "
                  f"Detected candidates: {profiles}")
        options = [] if ambiguous else ["@auto"]
        suggested = arguments[14] if not ambiguous and len(arguments) > 14 else ""
        if options:
            prompt += " Choose @auto to keep automatic profile selection."
        questions.append(question("karate_app_profiles", prompt, "string",
                                  options, suggested=suggested or None))
    if java_homes:
        questions.append(question("code_java_home", "Which compatible JDK should this repository use? "
                                  f"The lowest compatible major is recommended.\n{java_details}", "choice",
                                  java_homes.splitlines(), suggested=java_recommended))
    if arguments[11:12] == ["true"]:
        questions.append(question("use_mvnd",
                                  "Use Maven Daemon by default for MCP formatting and named tests in this worktree? "
                                  f"Project Maven selection: {arguments[12]}. The daemon uses its bundled Maven. "
                                  "Project Enforcer rules still apply.",
                                  "boolean", [True, False]))
    path = Path(repo) / ".makevn/config"
    config = path.read_bytes() if path.is_file() else b""
    return {"questions": questions, "setupToken": setup_token(Path(repo), questions, config), "available": True}


def answer_updates(repo, setup, answers):
    if not isinstance(answers, dict) or not answers:
        raise ValueError("answers must be a nonempty object keyed by question id.")
    questions = {item["id"]: item for item in setup["questions"]}
    updates = {}
    for identifier, value in answers.items():
        if identifier == "compose_env_file":
            updates[SETTINGS[identifier]] = compose_env_file(repo, value)
            continue
        if identifier in ("compose_project_scope", "kafka_bootstrap_servers"):
            updates[SETTINGS[identifier]] = explicit_worktree_setting(identifier, value)
            continue
        if identifier not in questions:
            raise ValueError(f"Question {identifier!r} is unknown or no longer pending; ask the updated questions.")
        item = questions[identifier]
        if item["type"] == "boolean":
            if type(value) is not bool:
                raise ValueError(f"{identifier} requires a boolean answer.")
            value = "TRUE" if value else ("FALSE" if identifier == "use_mvnd" else "")
        else:
            if not isinstance(value, str) or "\0" in value or "\n" in value or "\r" in value:
                raise ValueError(f"{identifier} requires a single-line string answer.")
            if identifier in ("boot_compose", "e2e_compose") and value not in item["options"]:
                if not Path(value).is_absolute() or not Path(value).is_file():
                    raise ValueError(f"{identifier} requires an absolute path to an existing Compose file or none.")
            elif item["type"] == "choice" and value not in item["options"]:
                raise ValueError(f"{identifier} must select a currently available option.")
            if identifier == "app_health_url" and not valid_health_url(value):
                raise ValueError("Use an HTTP(S) health URL without whitespace.")
            if identifier == "karate_app_profiles" and value not in item["options"] and not valid_profiles(value):
                raise ValueError("Use a comma-separated list of literal Spring profile names.")
        updates[SETTINGS[identifier]] = value
    return updates


def compose_env_file(repo, value):
    if not isinstance(value, str) or any(character in value for character in "\0\r\n"):
        raise ValueError("compose_env_file requires a single-line path or an empty string.")
    if not value:
        return value
    path = Path(repo) / value
    if path.resolve() == (Path(repo) / ".makevn/config").resolve():
        raise ValueError("Select a Compose environment file other than .makevn/config.")
    if not path.is_file():
        raise ValueError(f"Compose environment file {value!r} must be an existing file. Resolve relative paths from the worktree root.")
    return value


def explicit_worktree_setting(identifier, value):
    if identifier == "compose_project_scope":
        if value not in ("compose", "worktree"):
            raise ValueError("compose_project_scope must be compose or worktree.")
    elif not isinstance(value, str) or any(character in value for character in "\0\r\n"):
        raise ValueError("kafka_bootstrap_servers requires a single-line string.")
    elif value:
        parse_endpoints(value)
    return value


def apply_answers(repo, request, snapshot):
    if snapshot["repository_analysis"]["repository_support_status"] != "supported":
        raise ValueError("No Maven project detected; configuration was not changed.")
    if snapshot["suggested_next_step"]["next"]:
        raise ValueError("Follow doctor's initialization recommendation before answering setup questions.")
    path = Path(repo) / ".makevn/config"
    original = path.read_bytes()
    setup = snapshot["interactive_setup"]
    token = setup_token(Path(repo), setup["questions"], original)
    if request.get("setupToken") != token or setup["setupToken"] != token:
        raise StaleSetupToken("Doctor configuration or questions changed; ask the updated questions before applying answers.")
    answers = request.get("answers")
    if isinstance(answers, dict) and "compose_ports" in answers:
        if len(answers) != 1:
            raise ValueError("Submit compose_ports separately from other doctor answers.")
        apply_compose_ports(repo, path, original, snapshot, answers["compose_ports"])
    else:
        write_config(path, answer_updates(repo, setup, answers), original)


def apply_compose_ports(repo, config, original, snapshot, ports):
    sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "docker"))
    from port_config import PortConflict, save_ports

    selection = snapshot.get("compose_env_file", "")
    path = Path(repo) / (selection or ".env")
    if path.resolve() == config.resolve():
        raise ValueError("Select a Compose environment file other than .makevn/config.")
    analysis = snapshot["repository_analysis"]
    stacks = {"Boot": analysis["docker_compose_file"], "Karate": analysis["docker_e2e_compose_file"]}
    with config_lock(config):
        if config.read_bytes() != original:
            raise StaleSetupToken("Configuration changed; run doctor and submit the proposal again.")

        def save_selection():
            _replace_config(config, {"MAKEVN_COMPOSE_ENV_FILE": ".env"}, original)

        try:
            save_ports(repo, path, stacks, ports, None if selection else save_selection)
        except PortConflict as error:
            report = {"status": "rejected", "conflicts": error.conflicts}
            print("Compose port result: " + json.dumps(report))
            raise
    print(f"Compose ports approved and saved to {path}.")
    print("Compose port result: " + json.dumps({"status": "approved", "file": str(path), "ports": ports}))


def main():
    command, *arguments = sys.argv[1:]
    if command == "questions":
        print(json.dumps(collect_questions(arguments)))
    elif command == "apply":
        repo, request = arguments
        apply_answers(repo, json.loads(request), json.load(sys.stdin))
    elif command in ("apply-compose-env-file", "apply-compose-ports"):
        repo, value = arguments
        snapshot = json.load(sys.stdin)
        answer = {"compose_ports": json.loads(value)} if command == "apply-compose-ports" else {"compose_env_file": value}
        request = {"setupToken": snapshot["interactive_setup"]["setupToken"], "answers": answer}
        apply_answers(repo, request, snapshot)
    elif command == "validate":
        identifier, value = arguments
        validator = {"app_health_url": valid_health_url, "karate_app_profiles": valid_profiles}[identifier]
        sys.exit(0 if validator(value) else 1)
    elif command == "set":
        path, key, value = arguments
        if key not in SETTINGS.values():
            raise ValueError("Unknown doctor setting.")
        write_config(Path(path), {key: value})


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, KeyError) as error:
        print(f"Doctor configuration unchanged: {error}", file=sys.stderr)
        sys.exit(3 if isinstance(error, StaleSetupToken) else 2)
