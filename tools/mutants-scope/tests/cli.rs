//! The whole `decide` command in a shallow clone, as CI runs it, with a
//! stand-in for curl that answers as GitHub does.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_mutants-scope"))
}

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("mutants-scope-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        // A fixture repository, not spar's own.
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// Commits a small workspace, applies `change`, commits again, and runs
/// `decide` on a depth-1 clone of the result. Returns GITHUB_OUTPUT and the log.
fn decide(name: &str, verdict: &str, change: fn(&Path)) -> (String, String, String) {
    let d = temp(name);
    let origin = d.join("origin");
    let manifest = |n: &str| format!("[package]\nname = \"{n}\"\nversion = \"0.0.0\"\n");
    write(
        &origin.join("Cargo.toml"),
        "[workspace]\nresolver = \"2\"\nmembers = [\"crates/spar-analysis\", \"crates/other\"]\n",
    );
    for n in ["spar-analysis", "other"] {
        write(&origin.join(format!("crates/{n}/Cargo.toml")), &manifest(n));
        write(
            &origin.join(format!("crates/{n}/src/lib.rs")),
            &format!("// {n}\n").repeat(9),
        );
    }
    write(&origin.join("docs/a.md"), "a\n");
    write(
        &origin.join("crates/spar-analysis/src/extra.rs"),
        &"// extra\n".repeat(9),
    );
    git(&origin, &["init", "-q", "-b", "main"]);
    git(&origin, &["add", "."]);
    git(&origin, &["commit", "-qm", "measured"]);
    let sha = git(&origin, &["rev-parse", "HEAD"]);
    change(&origin);
    git(&origin, &["add", "-A", "."]);
    git(&origin, &["commit", "-qm", "now"]);
    let url = format!("file://{}", origin.display());
    git(&d, &["clone", "-q", "--depth=1", &url, "work"]);

    write(
        &d.join("runs.json"),
        &format!(
            r#"{{"workflow_runs":[{{"id":7,"head_sha":"{sha}","head_branch":"main",
                "event":"push","head_repository":{{"full_name":"o/r"}}}}]}}"#
        ),
    );
    write(
        &d.join("jobs.json"),
        &format!(
            r#"{{"total_count":1,"jobs":[{{"name":"Mutation Testing","steps":[
                {{"name":"Check surviving mutants","conclusion":"{verdict}"}},
                {{"name":"The full run finished","conclusion":"success"}}]}}]}}"#
        ),
    );
    // Fails like curl unless the token comes in on stdin.
    let curl = d.join("bin/curl");
    write(
        &curl,
        &format!(
            "#!/bin/sh\ngrep -q 'Authorization: Bearer t0k' || exit 22\n\
             case \"$*\" in\n  *t0k*) exit 22;;\n\
             *https://api.github.com/repos/o/r/actions/workflows/ci.yml/runs?branch=main*) cat '{0}/runs.json';;\n\
             *https://api.github.com/repos/o/r/actions/runs/7/jobs*) cat '{0}/jobs.json';;\n\
             *) exit 22;;\nesac\n",
            d.display()
        ),
    );
    fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).unwrap();
    write(&d.join("output"), "before=1\n");
    let path = format!(
        "{}:{}",
        d.join("bin").display(),
        std::env::var("PATH").unwrap()
    );
    let out = bin()
        .arg("decide")
        .current_dir(d.join("work"))
        .env("PATH", path)
        .env("GITHUB_REPOSITORY", "o/r")
        .env("GITHUB_EVENT_NAME", "push")
        .env("GITHUB_TOKEN", "t0k")
        .env("GITHUB_OUTPUT", d.join("output"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let written = fs::read_to_string(d.join("output")).unwrap();
    fs::remove_dir_all(&d).unwrap();
    (written, String::from_utf8(out.stdout).unwrap(), sha)
}

#[test]
fn an_unrelated_change_repeats_the_result() {
    let (out, log, sha) = decide("unrelated", "failure", |o| {
        write(&o.join("docs/b.md"), "b\n");
        write(&o.join("crates/other/src/lib.rs"), "// new\n");
    });
    assert_eq!(
        out,
        format!("before=1\nmode=repeat\npassed=false\nsha={sha}\nrun=7\n"),
        "{log}"
    );
    let (out, _, _) = decide("green", "success", |o| write(&o.join("docs/b.md"), "b\n"));
    assert!(out.contains("mode=repeat\npassed=true\n"), "{out}");
}

/// The case a comparison with rename detection misses: git then lists only the
/// new path, which looks unrelated.
#[test]
fn a_file_moved_out_of_the_crate_means_a_full_run() {
    let (out, log, _) = decide("moved", "success", |o| {
        git(
            o,
            &["mv", "crates/spar-analysis/src/extra.rs", "docs/extra.md"],
        );
    });
    assert_eq!(out, "before=1\nmode=full\n");
    let want = "full run: crates/spar-analysis/src/extra.rs changed";
    assert!(log.starts_with(want), "{log}");
}

#[test]
fn a_change_in_the_crate_means_a_full_run() {
    let (out, log, _) = decide("changed", "success", |o| {
        write(&o.join("crates/spar-analysis/src/lib.rs"), "// new\n");
    });
    assert_eq!(out, "before=1\nmode=full\n");
    assert!(
        log.starts_with("full run: crates/spar-analysis/src/lib.rs changed"),
        "{log}"
    );
}

#[test]
fn decide_without_its_environment_fails_and_writes_nothing() {
    let out = bin()
        .arg("decide")
        .env_remove("GITHUB_REPOSITORY")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("::error::GITHUB_REPOSITORY"));
}

#[test]
fn the_report_commands_read_the_nested_report() {
    let d = temp("report");
    let dir = d.to_str().unwrap();
    let run = |args: &[&str]| bin().args(args).output().unwrap().status.code();
    assert_eq!(run(&["finished", dir]), Some(1), "no report");
    assert_eq!(run(&["lib", dir, "0"]), Some(0), "nothing selected");
    let report = |missed: u64| {
        let text = format!(
            r#"{{"end_time":"x","missed":{missed},"caught":1,"unviable":0,"timeout":0,"total_mutants":{}}}"#,
            missed + 1
        );
        write(&d.join("mutants.out/outcomes.json"), &text);
    };
    report(1);
    assert_eq!(run(&["finished", dir]), Some(0));
    assert_eq!(run(&["lib", dir, "2"]), Some(1), "a survivor");
    report(0);
    assert_eq!(run(&["lib", dir, "0"]), Some(0));
    assert_eq!(run(&["lib", dir, "x"]), Some(1), "no exit code");
    write(&d.join("mutants.out/outcomes.json"), "{");
    assert_eq!(run(&["lib", dir, "0"]), Some(1), "not JSON");
    fs::remove_file(d.join("mutants.out/outcomes.json")).unwrap();
    fs::create_dir(d.join("mutants.out/outcomes.json")).unwrap();
    assert_eq!(run(&["lib", dir, "0"]), Some(1), "unreadable is not absent");
    assert_eq!(run(&[]), Some(1));
    fs::remove_dir_all(&d).unwrap();
}
