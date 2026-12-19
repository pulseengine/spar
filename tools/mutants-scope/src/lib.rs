//! Decides whether the full mutation check of `spar-analysis` must run on
//! main, or whether the last full result still holds (owner decision
//! 20261218T214804-e32b44, option skip-unaffected).
//!
//! The result can be repeated only if nothing the check depends on changed
//! since the commit that was measured. Every doubt means a full run: any error,
//! any unexpected answer, no finished run in sight.

use serde_json::Value;
use std::collections::BTreeSet;

/// The job in ci.yml whose steps carry the result.
pub const JOB: &str = "Mutation Testing";
/// The step that compares the survivors with the limit.
pub const VERDICT_STEP: &str = "Check surviving mutants";
/// The step that succeeds only after a complete full run. Without it a failed
/// verdict step could also mean a run that broke off, which is not a result.
pub const FINISHED_STEP: &str = "The full run finished";
/// The crate the full check mutates.
pub const PACKAGE: &str = "spar-analysis";

/// Files outside the crates that the full check depends on.
const FILES: [&str; 4] = [
    "Cargo.lock",
    "Cargo.toml",
    ".github/workflows/ci.yml",
    "tools/check_mutants_report.py",
];
/// Directories outside the crates: cargo's own configuration and this tool.
const DIRS: [&str; 2] = [".cargo", "tools/mutants-scope"];

/// Where the decision gets its facts. The tests put a fake here.
pub trait Source {
    /// GitHub's list of ci.yml runs on main, newest first.
    fn runs(&self) -> Result<Value, String>;
    /// GitHub's list of the jobs of one run.
    fn jobs(&self, run: u64) -> Result<Value, String>;
    /// Both paths of every file that differs between `sha` and the checkout.
    fn changed_since(&self, sha: &str) -> Result<Vec<String>, String>;
    /// `cargo metadata --no-deps`.
    fn metadata(&self) -> Result<Value, String>;
}

/// A full run that finished, with its result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Measured {
    pub passed: bool,
    pub sha: String,
    pub run: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    Full(String),
    Repeat(Measured),
}

/// The decision for this run. `event` is `github.event_name`.
pub fn decide(source: &dyn Source, event: &str, repo: &str) -> Decision {
    // The weekly run and a run somebody started by hand always measure.
    if event != "push" {
        return Decision::Full(format!("event {} always runs the full check", shown(event)));
    }
    match affected(source, repo) {
        Ok((measured, None)) => Decision::Repeat(measured),
        Ok((measured, Some(path))) => Decision::Full(format!(
            "{} changed since {}, the last commit measured",
            shown(&path),
            measured.sha
        )),
        Err(why) => Decision::Full(shown(&why)),
    }
}

fn affected(source: &dyn Source, repo: &str) -> Result<(Measured, Option<String>), String> {
    let measured = last_measured(source, repo)?;
    let dirs = crate_dirs(&source.metadata()?, PACKAGE)?;
    let changed = source.changed_since(&measured.sha)?;
    let hit = changed.into_iter().find(|path| relevant(path, &dirs));
    Ok((measured, hit))
}

/// The newest run on main whose full check finished.
pub fn last_measured(source: &dyn Source, repo: &str) -> Result<Measured, String> {
    let runs = source.runs()?;
    let runs = runs["workflow_runs"]
        .as_array()
        .ok_or("the list of runs has no workflow_runs")?;
    for run in runs {
        // A fork can name its branch main too, so the repository counts.
        let on_main = run["head_branch"] == "main"
            && run["head_repository"]["full_name"] == repo
            && ["push", "schedule", "workflow_dispatch"]
                .iter()
                .any(|e| run["event"] == *e);
        if !on_main {
            continue;
        }
        let id = run["id"].as_u64().ok_or("a run has no id")?;
        let sha = run["head_sha"].as_str().unwrap_or_default();
        if sha.len() != 40 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("run {id} has no usable head_sha"));
        }
        if let Some(passed) = result_of(&source.jobs(id)?)? {
            return Ok(Measured {
                passed,
                sha: sha.to_owned(),
                run: id,
            });
        }
    }
    Err(format!(
        "none of the {} newest runs on main finished a full check",
        runs.len()
    ))
}

/// The result in one run's jobs, or None if it holds no finished full check.
fn result_of(jobs: &Value) -> Result<Option<bool>, String> {
    let list = jobs["jobs"]
        .as_array()
        .ok_or("the list of jobs has no jobs")?;
    if jobs["total_count"].as_u64() != Some(list.len() as u64) {
        return Err("the list of jobs is incomplete".to_owned());
    }
    let named: Vec<&Value> = list.iter().filter(|j| j["name"] == JOB).collect();
    let job = match named[..] {
        // A run that still waits for its turn has no jobs yet.
        [] => return Ok(None),
        [job] => job,
        _ => return Err(format!("{} jobs are named {JOB}", named.len())),
    };
    let conclusion = |step: &str| {
        job["steps"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|s| s["name"] == step)
            .and_then(|s| s["conclusion"].as_str())
    };
    if conclusion(FINISHED_STEP) != Some("success") {
        return Ok(None);
    }
    Ok(match conclusion(VERDICT_STEP) {
        Some("success") => Some(true),
        Some("failure") => Some(false),
        _ => None,
    })
}

/// The directories of `package` and of every workspace crate it uses, directly
/// or not, for tests and builds too. Relative to the workspace.
pub fn crate_dirs(metadata: &Value, package: &str) -> Result<BTreeSet<String>, String> {
    let packages = metadata["packages"]
        .as_array()
        .ok_or("cargo metadata has no packages")?;
    let root = metadata["workspace_root"]
        .as_str()
        .ok_or("cargo metadata has no workspace_root")?;
    let dir_of = |p: &Value| -> Option<String> {
        let manifest = p["manifest_path"].as_str()?;
        Some(manifest.strip_suffix("/Cargo.toml")?.to_owned())
    };
    let first = packages
        .iter()
        .find(|p| p["name"] == package)
        .and_then(dir_of)
        .ok_or_else(|| format!("cargo metadata does not list {package}"))?;

    let mut seen = BTreeSet::new();
    let mut todo = vec![first];
    while let Some(dir) = todo.pop() {
        if !seen.insert(dir.clone()) {
            continue;
        }
        let found = packages
            .iter()
            .find(|p| dir_of(p).as_ref() == Some(&dir))
            .ok_or_else(|| format!("{dir} is used but is not a workspace crate"))?;
        let deps = found["dependencies"]
            .as_array()
            .ok_or_else(|| format!("{dir} has no list of dependencies"))?;
        todo.extend(
            deps.iter()
                .filter_map(|d| d["path"].as_str())
                .map(str::to_owned),
        );
    }
    seen.into_iter()
        .map(|dir| {
            dir.strip_prefix(root)
                .and_then(|d| d.strip_prefix('/'))
                .map(str::to_owned)
                .ok_or_else(|| format!("{dir} is not below the workspace"))
        })
        .collect()
}

/// The paths in the output of `git diff --name-only -z`.
pub fn paths(out: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(out)
        .split_terminator('\0')
        .map(str::to_owned)
        .collect()
}

/// Can a change to `path` change the result of the full check?
pub fn relevant(path: &str, crate_dirs: &BTreeSet<String>) -> bool {
    let below = |dir: &str| {
        path.strip_prefix(dir)
            .is_some_and(|rest| rest.starts_with('/'))
    };
    FILES.contains(&path) || DIRS.iter().any(|d| below(d)) || crate_dirs.iter().any(|d| below(d))
}

/// Did this outcomes.json come from a run that reached its end?
pub fn finished(outcomes: &Value) -> Result<u64, String> {
    if outcomes["end_time"].as_str().is_none() {
        return Err("outcomes.json has no end_time: the run broke off".to_owned());
    }
    let count = |key: &str| {
        outcomes[key]
            .as_u64()
            .ok_or_else(|| format!("outcomes.json has no {key}"))
    };
    let total = count("total_mutants")?;
    let sum = count("missed")? + count("caught")? + count("unviable")? + count("timeout")?;
    if total == 0 || sum != total {
        return Err(format!("{sum} of {total} mutants have a result"));
    }
    Ok(total)
}

/// Judges the `--lib` pass over the changed lines in the merge queue. It runs
/// the command the full check uses, so a survivor here is one main would count.
/// `exit` is cargo-mutants' exit code, `outcomes` its outcomes.json if written.
///
/// Whether the diff selects anything at all is judged by the in-diff check of
/// the same job, over the whole workspace and the same diff.
pub fn judge_lib(exit: i32, outcomes: Option<&Value>) -> Result<String, String> {
    let Some(outcomes) = outcomes else {
        return match exit {
            0 => Ok(format!("no mutant of {PACKAGE} in the changed lines")),
            _ => Err(format!(
                "cargo mutants exited with {exit} and wrote no report"
            )),
        };
    };
    // 0: all caught, 2: survivors, 3: timeouts. Anything else is no result.
    if ![0, 2, 3].contains(&exit) {
        return Err(format!("cargo mutants exited with {exit}"));
    }
    let total = finished(outcomes)?;
    match outcomes["missed"].as_u64() {
        Some(0) => Ok(format!("{total} mutants of {PACKAGE}, none survived")),
        missed => Err(format!(
            "{} of {total} mutants survive the unit tests of {PACKAGE}. Tests in \
             another crate do not count here: main runs this crate's own unit \
             tests only, and would turn red",
            missed.unwrap_or(total)
        )),
    }
}

/// `text` as it may appear in a CI log. The runner reads commands from the log,
/// so everything outside a small set of characters becomes `?`.
pub fn shown(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' => c,
            ' ' | '/' | '.' | '_' | '-' | ',' | '(' | ')' => c,
            _ => '?',
        })
        .collect()
}

#[cfg(test)]
mod tests;
