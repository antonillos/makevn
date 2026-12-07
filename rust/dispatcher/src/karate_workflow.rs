//! Detection of the workflow lines that carry Karate profile evidence.
//!
//! Ports `karate_scope_lines` from karate_profiles.py: only ordinary
//! indentation-based job/step scopes count, and unidentified layouts are
//! ignored rather than attributed to a neighbouring job.

use crate::doctor_detection::{line_is_karate_command, line_is_karate_label};

/// A workflow file's lines as (number, comment-stripped text) pairs.
pub(crate) type NumberedLines = Vec<(usize, String)>;

pub(crate) fn karate_scope_lines(text: &str) -> NumberedLines {
    let lines: NumberedLines = text
        .lines()
        .enumerate()
        .map(|(number, line)| (number + 1, strip_comment(line)))
        .collect();
    let Some(jobs) = lines.iter().position(|(_, line)| is_jobs_header(line)) else {
        return Vec::new();
    };
    let scopes = job_scopes(&lines, jobs);
    let mut eligible: NumberedLines = Vec::new();
    for scope in scopes {
        collect_scope(scope, &mut eligible);
    }
    if !eligible.is_empty() {
        append_workflow_env(&lines, jobs, &mut eligible);
    }
    eligible
}

fn is_jobs_header(line: &str) -> bool {
    line.trim_matches([' ', '\t']) == "jobs:"
}

struct JobScope {
    job: Vec<(usize, String)>,
    steps: Steps,
}

fn job_scopes(lines: &NumberedLines, jobs: usize) -> Vec<JobScope> {
    let body = job_body(lines, jobs);
    let Some(indent) = body.first().map(|(_, line)| indentation(line)) else {
        return Vec::new();
    };
    let starts = job_starts(&body, indent);
    starts
        .iter()
        .map(|&start| single_scope(&body, &starts, start))
        .filter_map(|scope| scope)
        .collect()
}

fn single_scope(body: &NumberedLines, starts: &[usize], start: usize) -> Option<JobScope> {
    let end = next_job_bound(starts, start, body.len());
    let job = body[start..end].to_vec();
    let indent = body.first().map(|(_, line)| indentation(line))?;
    let child_indent = minimum_child_indent(&job, indent);
    let steps = extract_steps(&job, child_indent);
    Some(JobScope { job, steps })
}

fn collect_scope(scope: JobScope, eligible: &mut NumberedLines) {
    if !job_is_karate(&scope.job, &scope.steps) {
        return;
    }
    eligible.extend(
        scope.job[..scope.steps.at.min(scope.job.len())]
            .iter()
            .cloned(),
    );
    for step in &scope.steps.groups {
        if step_is_karate(step) || step_starts_app(step) {
            eligible.extend(step.iter().cloned());
        }
    }
}

fn strip_comment(line: &str) -> String {
    line.split('#').next().unwrap_or(line).to_owned()
}

fn indentation(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn job_body(lines: &NumberedLines, jobs: usize) -> NumberedLines {
    let mut body = Vec::new();
    for entry in &lines[jobs + 1..] {
        let line = &entry.1;
        if !line.trim().is_empty() && !line.starts_with(' ') {
            break;
        }
        if !line.trim().is_empty() {
            body.push(entry.clone());
        }
    }
    body
}

fn job_starts(body: &NumberedLines, indent: usize) -> Vec<usize> {
    body.iter()
        .enumerate()
        .filter(|(_, (_, line))| indentation(line) == indent && is_job_key(line))
        .map(|(start, _)| start)
        .collect()
}

fn is_job_key(line: &str) -> bool {
    let rest = &line[indentation(line)..];
    let Some(colon) = rest.find(':') else {
        return false;
    };
    let key = &rest[..colon];
    !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '"' | '\''))
}

fn next_job_bound(starts: &[usize], current: usize, body_len: usize) -> usize {
    starts
        .iter()
        .find(|&&start| start > current)
        .copied()
        .unwrap_or(body_len)
}

fn minimum_child_indent(job: &[(usize, String)], fallback: usize) -> usize {
    job.iter()
        .skip(1)
        .map(|(_, line)| indentation(line))
        .min()
        .unwrap_or(fallback + 2)
}

struct Steps {
    at: usize,
    end: usize,
    groups: Vec<NumberedLines>,
}

fn extract_steps(job: &[(usize, String)], child_indent: usize) -> Steps {
    let at = job
        .iter()
        .position(|(_, line)| indentation(line) == child_indent && line.trim() == "steps:")
        .unwrap_or(job.len());
    let end = if at >= job.len() {
        job.len()
    } else {
        (at + 1..job.len())
            .find(|&index| indentation(&job[index].1) == child_indent && is_job_key(&job[index].1))
            .unwrap_or(job.len())
    };
    let plain = at < job.len() && job[at].1.trim() == "steps:";
    let groups = if plain {
        grouped_steps(&job[at + 1..end])
    } else {
        Vec::new()
    };
    Steps { at, end, groups }
}

fn grouped_steps(step_lines: &[(usize, String)]) -> Vec<NumberedLines> {
    let Some(step_indent) = step_lines
        .iter()
        .find(|(_, line)| line.trim_start().starts_with("- "))
        .map(|(_, line)| indentation(line))
    else {
        return Vec::new();
    };
    let prefix = format!("{}- ", " ".repeat(step_indent));
    let starts: Vec<usize> = step_lines
        .iter()
        .enumerate()
        .filter(|(_, (_, line))| line.starts_with(&prefix))
        .map(|(index, _)| index)
        .collect();
    if starts.is_empty() {
        return Vec::new();
    }
    let mut grouped = Vec::new();
    for (index, start) in starts.iter().enumerate() {
        let end = starts.get(index + 1).copied().unwrap_or(step_lines.len());
        grouped.push(step_lines[*start..end].to_vec());
    }
    grouped
}
fn job_is_karate(job: &[(usize, String)], steps: &Steps) -> bool {
    let job_id = job_id(job);
    if line_is_karate_label(job_id) {
        return true;
    }
    let prefix = &job[..steps.at.min(job.len())];
    let between = &job[steps.end.min(job.len())..];
    let step_items: NumberedLines = steps
        .groups
        .iter()
        .flat_map(|group| group.iter().cloned())
        .collect();
    labelled_any(prefix) || labelled_any(between) || labelled_any(&step_items)
}

fn job_id(job: &[(usize, String)]) -> &str {
    job.first()
        .and_then(|(_, line)| line.trim().split(':').next())
        .map(|key| key.trim().trim_matches(['"', '\'']))
        .unwrap_or("")
}

fn step_is_karate(step: &[(usize, String)]) -> bool {
    labelled_any(step)
}

fn step_starts_app(step: &NumberedLines) -> bool {
    step.iter().any(|(_, line)| {
        let lower = line.to_ascii_lowercase();
        lower.contains("makevn run-app")
            || (line.contains("java") && line.contains("-jar"))
            || (lower.contains("name:") && lower.contains("start") && lower.contains("application"))
    })
}

fn labelled_any(lines: &[(usize, String)]) -> bool {
    lines.iter().any(|(_, line)| {
        if line_is_karate_command(line) {
            return true;
        }
        let trimmed = line.trim_start();
        let trimmed = trimmed.strip_prefix("- ").unwrap_or(trimmed);
        let Some((key, rest)) = trimmed.split_once(':') else {
            return false;
        };
        matches!(key.trim(), "name" | "uses") && line_is_karate_label(rest)
    })
}

/// Workflow-level `env:` lines are inherited by identified Karate jobs.
fn append_workflow_env(lines: &NumberedLines, jobs: usize, eligible: &mut NumberedLines) {
    let mut global_env = false;
    for entry in &lines[..jobs] {
        let line = &entry.1;
        if !line.trim().is_empty() && !line.starts_with(' ') {
            global_env = line.trim() == "env:";
        }
        if global_env {
            eligible.push(entry.clone());
        }
    }
}

#[cfg(test)]
#[path = "karate_workflow_test.rs"]
mod tests;
