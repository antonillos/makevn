use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;

struct SelectedTest<'a> {
    base: &'a Path,
    module: &'a OsStr,
    boot_module: &'a OsStr,
    name: &'a OsStr,
    selector: &'a OsStr,
    integration: bool,
    fast: bool,
    executable: &'a OsStr,
    containers: &'a OsStr,
    cli_flags: &'a OsStr,
    prop_flags: &'a OsStr,
    extra: &'a [OsString],
}

pub(crate) fn plan(args: &[OsString]) -> Result<Vec<OsString>, String> {
    let [base, module, boot_module, name, selector, engine, fast, executable, containers, cli_flags, prop_flags, extra @ ..] =
        args
    else {
        return Err("invalid selected-test planner arguments".into());
    };
    let plan = SelectedTest {
        base: Path::new(base),
        module,
        boot_module,
        name,
        selector,
        integration: engine == "integration",
        fast: fast == "true",
        executable,
        containers,
        cli_flags,
        prop_flags,
        extra,
    };
    plan.argv()
}

impl SelectedTest<'_> {
    fn argv(&self) -> Result<Vec<OsString>, String> {
        if self.fast {
            self.check_compiled()?;
        }

        let mut argv = Vec::new();
        if self.integration && !self.containers.is_empty() {
            argv.extend(["env".into(), prefixed("LOCAL_CONTAINERS=", self.containers)]);
        }
        argv.push(self.executable.to_owned());

        let mut cli = flag_words(self.cli_flags);
        append_flag(&mut cli, "-nsu".into());
        argv.extend(cli);
        argv.extend(["-f".into(), self.base.join("pom.xml").into_os_string()]);
        if !self.module.is_empty() {
            argv.extend(["-pl".into(), self.module.to_owned(), "-am".into()]);
        }
        argv.extend(self.goals().iter().map(OsString::from));
        argv.extend(self.properties());
        argv.extend_from_slice(self.extra);
        Ok(argv)
    }

    fn check_compiled(&self) -> Result<(), String> {
        let name = self.name.to_string_lossy();
        if self.integration
            && !self
                .base
                .join(self.boot_module)
                .join("target/classes")
                .is_dir()
        {
            let boot = self.boot_module.to_string_lossy();
            return Err(format!(
                "boot module not compiled ({boot}). Run 'makevn test --name {name}' first."
            ));
        }
        if !self
            .base
            .join(self.module)
            .join("target/test-classes")
            .is_dir()
        {
            let module = if self.module.is_empty() {
                "root project".into()
            } else {
                self.module.to_string_lossy()
            };
            return Err(format!(
                "test classes not compiled for {module}. Run 'makevn test --name {name}' first."
            ));
        }
        Ok(())
    }

    fn goals(&self) -> &'static [&'static str] {
        match (self.integration, self.fast) {
            (false, false) => &["test"],
            (false, true) => &["surefire:test"],
            (true, false) => &["test-compile", "failsafe:integration-test"],
            (true, true) => &["failsafe:integration-test"],
        }
    }

    fn properties(&self) -> Vec<OsString> {
        let mut properties = flag_words(self.prop_flags);
        let prefix = if self.integration {
            "-Dit.test="
        } else {
            "-Dtest="
        };
        append_flag(&mut properties, prefixed(prefix, self.selector));
        for property in [
            "-Dfailsafe.failIfNoSpecifiedTests=false",
            "-Dsurefire.failIfNoSpecifiedTests=false",
            "-Dmaven.build.cache.enabled=false",
        ] {
            append_flag(&mut properties, property.into());
        }
        if !self.integration {
            append_flag(&mut properties, "-Dsurefire.testFailureIgnore=false".into());
        }
        properties
    }
}

fn prefixed(prefix: &str, value: &OsStr) -> OsString {
    let mut result = OsString::from(prefix);
    result.push(value);
    result
}

fn flag_words(flags: &OsStr) -> Vec<OsString> {
    // Configured flag strings use Bash's default read -r -a field splitting.
    flags
        .as_bytes()
        .split(|byte| *byte == b'\n')
        .next()
        .unwrap_or_default()
        .split(|byte| matches!(byte, b' ' | b'\t'))
        .filter(|word| !word.is_empty())
        .map(|word| OsString::from_vec(word.to_vec()))
        .collect()
}

fn append_flag(flags: &mut Vec<OsString>, flag: OsString) {
    if !flags.contains(&flag) {
        flags.push(flag);
    }
}

#[cfg(test)]
#[path = "test_plan_test.rs"]
mod tests;
