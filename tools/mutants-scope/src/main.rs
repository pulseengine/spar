//! `decide` writes `mode`, and for a repeated result `passed`, `sha` and `run`,
//! to $GITHUB_OUTPUT. `finished DIR` and `lib DIR EXIT` judge a report.

use serde_json::Value;
use spar_mutants_scope::{Decision, Source, decide, finished, judge_lib, paths, shown};
use std::io::Write;
use std::process::{Command, Stdio};

struct GitHub {
    repo: String,
    token: String,
}

fn env(name: &str) -> Result<String, String> {
    std::env::var(name)
        .ok()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| format!("{name} is not set"))
}

fn output(command: &mut Command) -> Result<Vec<u8>, String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let out = command
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("cannot run {name}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{name} failed: {}", out.status));
    }
    Ok(out.stdout)
}

fn json(bytes: &[u8]) -> Result<Value, String> {
    serde_json::from_slice(bytes).map_err(|e| format!("not JSON: {e}"))
}

impl GitHub {
    fn get(&self, path: &str) -> Result<Value, String> {
        // The token goes through stdin, not the command line, which every
        // process on the machine can read.
        let mut child = Command::new("curl")
            .args(["--silent", "--show-error", "--fail", "--max-time", "60"])
            .args(["--retry", "2", "--config", "-"])
            .arg(format!("https://api.github.com/repos/{}/{path}", self.repo))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot run curl: {e}"))?;
        let header = format!("header = \"Authorization: Bearer {}\"\n", self.token);
        let sent = child
            .stdin
            .take()
            .ok_or("curl has no stdin")?
            .write_all(header.as_bytes());
        let out = child.wait_with_output().map_err(|e| format!("curl: {e}"))?;
        sent.map_err(|e| format!("curl took no input: {e}"))?;
        if !out.status.success() {
            return Err(format!("curl failed: {}", out.status));
        }
        json(&out.stdout)
    }
}

impl Source for GitHub {
    fn runs(&self) -> Result<Value, String> {
        self.get("actions/workflows/ci.yml/runs?branch=main&per_page=30")
    }

    fn jobs(&self, run: u64) -> Result<Value, String> {
        self.get(&format!("actions/runs/{run}/jobs?per_page=100"))
    }

    /// --no-renames: a moved file counts as two changes, so its old path is
    /// listed too. Two trees are compared, so the history between is not needed.
    fn changed_since(&self, sha: &str) -> Result<Vec<String>, String> {
        output(Command::new("git").args(["fetch", "-q", "--no-tags", "--depth=1", "origin", sha]))?;
        let diff = ["diff", "--name-only", "--no-renames", "-z", sha, "HEAD"];
        Ok(paths(&output(Command::new("git").args(diff))?))
    }

    fn metadata(&self) -> Result<Value, String> {
        json(&output(Command::new("cargo").args([
            "metadata",
            "--no-deps",
            "--locked",
            "--format-version=1",
        ]))?)
    }
}

fn report(dir: &str) -> Result<Option<Value>, String> {
    let path = std::path::Path::new(dir).join("mutants.out/outcomes.json");
    match std::fs::read(&path) {
        Ok(bytes) => json(&bytes).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read the report: {e}")),
    }
}

fn run(args: &[&str]) -> Result<String, String> {
    match args {
        ["decide"] => {
            let repo = env("GITHUB_REPOSITORY")?;
            let github = GitHub {
                token: env("GITHUB_TOKEN")?,
                repo: repo.clone(),
            };
            let (output, text) = match decide(&github, &env("GITHUB_EVENT_NAME")?, &repo) {
                Decision::Full(why) => ("mode=full\n".to_owned(), format!("full run: {why}")),
                Decision::Repeat(m) => (
                    format!(
                        "mode=repeat\npassed={}\nsha={}\nrun={}\n",
                        m.passed, m.sha, m.run
                    ),
                    format!(
                        "nothing relevant changed since {}, measured in run {}",
                        m.sha, m.run
                    ),
                ),
            };
            std::fs::OpenOptions::new()
                .append(true)
                .open(env("GITHUB_OUTPUT")?)
                .and_then(|mut f| f.write_all(output.as_bytes()))
                .map_err(|e| format!("cannot write GITHUB_OUTPUT: {e}"))?;
            Ok(text)
        }
        ["finished", dir] => {
            let outcomes = report(dir)?.ok_or("there is no report")?;
            finished(&outcomes).map(|n| format!("the full run finished: {n} mutants"))
        }
        ["lib", dir, exit] => {
            let exit = exit.parse().map_err(|_| "EXIT is not a number")?;
            judge_lib(exit, report(dir)?.as_ref())
        }
        _ => Err("usage: mutants-scope decide | finished DIR | lib DIR EXIT".to_owned()),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match run(&args) {
        Ok(text) => println!("{text}"),
        Err(why) => {
            println!("::error::{}", shown(&why));
            std::process::exit(1);
        }
    }
}
