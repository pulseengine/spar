use super::*;
use serde_json::json;

const REPO: &str = "pulseengine/spar";
const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

struct Fake {
    runs: Result<Value, String>,
    jobs: Vec<(u64, Value)>,
    changed: Result<Vec<String>, String>,
    metadata: Result<Value, String>,
}

impl Source for Fake {
    fn runs(&self) -> Result<Value, String> {
        self.runs.clone()
    }
    fn jobs(&self, run: u64) -> Result<Value, String> {
        let found = self.jobs.iter().find(|(id, _)| *id == run);
        found
            .map(|(_, j)| j.clone())
            .ok_or_else(|| format!("no jobs for {run}"))
    }
    fn changed_since(&self, _: &str) -> Result<Vec<String>, String> {
        self.changed.clone()
    }
    fn metadata(&self) -> Result<Value, String> {
        self.metadata.clone()
    }
}

fn run(id: u64, sha: &str) -> Value {
    json!({"id": id, "head_sha": sha, "head_branch": "main", "event": "push",
           "head_repository": {"full_name": REPO}})
}

fn jobs(finished: &str, verdict: &str) -> Value {
    json!({"total_count": 2, "jobs": [
        {"name": "Format", "steps": []},
        {"name": JOB, "steps": [
            {"name": VERDICT_STEP, "conclusion": verdict},
            {"name": FINISHED_STEP, "conclusion": finished}]}]})
}

/// analysis uses hir (normal) and base (dev); hir uses syntax; cli uses analysis.
fn metadata() -> Value {
    let krate = |name: &str, deps: &[(&str, Value)]| {
        let mut list: Vec<Value> = deps
            .iter()
            .map(|(d, kind)| json!({"name": d, "kind": kind, "path": format!("/w/crates/{d}")}))
            .collect();
        list.push(json!({"name": "serde", "kind": null}));
        json!({"name": name, "manifest_path": format!("/w/crates/{name}/Cargo.toml"),
               "dependencies": list})
    };
    json!({"workspace_root": "/w", "packages": [
        krate("cli", &[(PACKAGE, Value::Null)]),
        krate(PACKAGE, &[("hir", Value::Null), ("base", json!("dev"))]),
        krate("hir", &[("syntax", Value::Null)]),
        krate("base", &[("hir", Value::Null)]),
        krate("syntax", &[("base", json!("dev"))])]})
}

fn fake(changed: &[&str]) -> Fake {
    Fake {
        runs: Ok(json!({"workflow_runs": [run(1, A)]})),
        jobs: vec![(1, jobs("success", "success"))],
        changed: Ok(changed.iter().map(|s| (*s).to_owned()).collect()),
        metadata: Ok(metadata()),
    }
}

fn repeated(source: &Fake) -> Option<Measured> {
    match decide(source, "push", REPO) {
        Decision::Repeat(m) => Some(m),
        Decision::Full(_) => None,
    }
}

#[test]
fn repeats_the_last_result_when_nothing_relevant_changed() {
    let mut f = fake(&[
        "docs/a.md",
        "crates/cli/src/main.rs",
        "crates/hir-x/src/lib.rs",
    ]);
    let want = |passed| {
        Some(Measured {
            passed,
            sha: A.to_owned(),
            run: 1,
        })
    };
    assert_eq!(repeated(&f), want(true));
    f.jobs = vec![(1, jobs("success", "failure"))];
    assert_eq!(repeated(&f), want(false), "a red result stays red");
    f.changed = Ok(vec![]);
    assert_eq!(repeated(&f), want(false));
}

#[test]
fn every_relevant_path_means_a_full_run() {
    for path in [
        "crates/spar-analysis/src/lib.rs",
        "crates/spar-analysis/Cargo.toml",
        "crates/hir/src/lib.rs",
        "crates/base/src/lib.rs",
        "crates/syntax/src/lib.rs",
        "Cargo.lock",
        "Cargo.toml",
        ".github/workflows/ci.yml",
        "tools/check_mutants_report.py",
        "tools/mutants-scope/src/lib.rs",
        ".cargo/mutants.toml",
    ] {
        assert_eq!(
            decide(&fake(&["docs/a.md", path]), "push", REPO),
            Decision::Full(format!(
                "{path} changed since {A}, the last commit measured"
            ))
        );
    }
}

#[test]
fn only_a_push_may_repeat_a_result() {
    for event in ["schedule", "workflow_dispatch", "merge_group", ""] {
        assert!(
            matches!(decide(&fake(&[]), event, REPO), Decision::Full(_)),
            "{event}"
        );
    }
}

#[test]
fn a_failed_lookup_means_a_full_run() {
    type Break = fn(&mut Fake);
    let cases: [(&str, Break); 13] = [
        ("no list of runs", |f| f.runs = Err("x".into())),
        ("an error object", |f| {
            f.runs = Ok(json!({"message": "Not Found"}))
        }),
        ("no run at all", |f| {
            f.runs = Ok(json!({"workflow_runs": []}))
        }),
        ("a bad sha", |f| {
            f.runs = Ok(json!({"workflow_runs": [run(1, "main")]}))
        }),
        ("a sha that is not hex", |f| {
            f.runs = Ok(json!({"workflow_runs": [run(1, &"z".repeat(40))]}));
        }),
        ("no jobs", |f| f.jobs = vec![]),
        ("an error object for jobs", |f| {
            f.jobs = vec![(1, json!({"message": "x"}))]
        }),
        ("a cut-off job list", |f| {
            f.jobs[0].1["total_count"] = json!(3)
        }),
        ("no such job", |f| {
            f.jobs[0].1["jobs"][1]["name"] = json!("Other")
        }),
        ("two such jobs", |f| {
            f.jobs[0].1["jobs"][0]["name"] = json!(JOB)
        }),
        ("no diff", |f| f.changed = Err("x".into())),
        ("no metadata", |f| f.metadata = Err("x".into())),
        ("no such crate", |f| {
            f.metadata.as_mut().unwrap()["packages"][1]["name"] = json!("x")
        }),
    ];
    assert!(repeated(&fake(&[])).is_some());
    for (what, brk) in cases {
        let mut f = fake(&[]);
        brk(&mut f);
        assert_eq!(repeated(&f), None, "{what}");
    }
}

#[test]
fn only_a_finished_full_run_on_main_counts() {
    let full = || jobs("success", "success");
    let older_is_used = |newer: Value, newer_jobs: Value| {
        let f = Fake {
            runs: Ok(json!({"workflow_runs": [newer, run(1, A)]})),
            jobs: vec![(2, newer_jobs), (1, full())],
            ..fake(&[])
        };
        repeated(&f).unwrap().run == 1
    };
    assert!(!older_is_used(run(2, B), full()), "the newest result wins");
    for event in ["schedule", "workflow_dispatch"] {
        let mut r = run(2, B);
        r["event"] = json!(event);
        assert!(!older_is_used(r, full()), "{event} counts");
    }
    let waiting = json!({"total_count": 0, "jobs": []});
    assert!(
        older_is_used(run(2, B), waiting),
        "a waiting run has no jobs"
    );
    // Broken off, skipped, still running, cancelled in the verdict step.
    for (finished, verdict) in [
        ("failure", "failure"),
        ("skipped", "skipped"),
        ("", ""),
        ("success", "cancelled"),
    ] {
        assert!(
            older_is_used(run(2, B), jobs(finished, verdict)),
            "{finished}/{verdict}"
        );
    }
    for (key, value) in [
        ("event", json!("pull_request")),
        ("head_branch", json!("other")),
        ("head_repository", json!({"full_name": "someone/spar"})),
    ] {
        let mut r = run(2, B);
        r[key] = value;
        assert!(older_is_used(r, full()), "{key}");
    }
}

#[test]
fn crate_dirs_follows_every_kind_of_dependency() {
    let dirs = crate_dirs(&metadata(), PACKAGE).unwrap();
    let want = [
        "crates/base",
        "crates/hir",
        "crates/spar-analysis",
        "crates/syntax",
    ];
    assert!(dirs.iter().eq(want.iter()), "{dirs:?}");

    let mut outside = metadata();
    outside["workspace_root"] = json!("/elsewhere");
    assert!(crate_dirs(&outside, PACKAGE).is_err());
    let mut missing = metadata();
    missing["packages"].as_array_mut().unwrap().pop();
    assert!(
        crate_dirs(&missing, PACKAGE).is_err(),
        "a crate nobody lists"
    );
}

/// The real workspace: the closure on 2026-12-19. A new dependency extends it
/// by itself; this fails if one silently disappears.
#[test]
fn the_real_closure_holds_the_crates_analysis_uses() {
    let out = std::process::Command::new(env!("CARGO"))
        .args(["metadata", "--no-deps", "--offline", "--format-version=1"])
        .output()
        .unwrap();
    let dirs = crate_dirs(&serde_json::from_slice(&out.stdout).unwrap(), PACKAGE).unwrap();
    for name in [
        "analysis", "annex", "base-db", "hir-def", "network", "parser", "syntax",
    ] {
        assert!(
            dirs.contains(&format!("crates/spar-{name}")),
            "{name}: {dirs:?}"
        );
    }
    assert!(!dirs.contains("crates/spar-cli"));
}

/// The tool finds the steps by name, so the workflow must use these names.
#[test]
fn the_workflow_has_the_steps_the_tool_looks_for() {
    let root = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../.github/workflows/ci.yml"
    );
    let yml = std::fs::read_to_string(root).unwrap();
    let lines = |want: String| yml.lines().filter(|l| *l == want).count();
    assert_eq!(lines(format!("    name: {JOB}")), 1);
    for step in [VERDICT_STEP, FINISHED_STEP] {
        assert_eq!(lines(format!("      - name: {step}")), 1, "{step}");
    }
    // Each step of the full run is skipped only on an explicit "repeat".
    let full = "steps.scope.outputs.mode != 'repeat'";
    assert_eq!(yml.matches(full).count(), 3);
}

fn outcomes(missed: u64, caught: u64, unviable: u64, timeout: u64) -> Value {
    json!({"end_time": "2026-12-19T00:00:00Z", "missed": missed, "caught": caught,
           "unviable": unviable, "timeout": timeout,
           "total_mutants": missed + caught + unviable + timeout})
}

#[test]
fn a_run_is_finished_only_with_every_mutant_judged() {
    assert_eq!(finished(&outcomes(4, 3, 2, 1)), Ok(10));
    assert!(
        finished(&outcomes(0, 0, 0, 0)).is_err(),
        "nothing was tested"
    );
    let mut cut = outcomes(4, 3, 2, 1);
    cut["end_time"] = Value::Null;
    assert!(finished(&cut).is_err(), "broken off");
    let mut short = outcomes(4, 3, 2, 1);
    short["total_mutants"] = json!(11);
    assert!(finished(&short).is_err(), "one has no result");
    for key in ["missed", "caught", "unviable", "timeout", "total_mutants"] {
        let mut gone = outcomes(4, 3, 2, 1);
        gone.as_object_mut().unwrap().remove(key);
        assert!(finished(&gone).is_err(), "{key}");
    }
}

#[test]
fn the_lib_pass_fails_on_survivors_and_on_anything_unclear() {
    assert!(judge_lib(0, None).unwrap().contains("no mutant"));
    assert!(judge_lib(4, None).is_err(), "no report and an error");
    assert!(
        judge_lib(0, Some(&outcomes(0, 2, 0, 0)))
            .unwrap()
            .contains("2 mutants")
    );
    assert!(judge_lib(3, Some(&outcomes(0, 2, 0, 1))).is_ok());
    assert!(
        judge_lib(0, Some(&outcomes(0, 0, 2, 0))).is_ok(),
        "main counts no survivor either"
    );
    let why = judge_lib(2, Some(&outcomes(14, 2, 0, 0))).unwrap_err();
    assert!(why.starts_with("14 of 16 mutants survive"), "{why}");
    assert!(
        judge_lib(4, Some(&outcomes(0, 2, 0, 0))).is_err(),
        "the unmutated tests failed"
    );
    let mut cut = outcomes(0, 2, 0, 0);
    cut["end_time"] = Value::Null;
    assert!(judge_lib(0, Some(&cut)).is_err());
}

#[test]
fn paths_are_split_at_nul_only() {
    assert_eq!(paths(b""), Vec::<String>::new());
    assert_eq!(
        paths("a b\0c\nd\0\u{fc}.rs\0".as_bytes()),
        ["a b", "c\nd", "\u{fc}.rs"]
    );
}

#[test]
fn shown_leaves_no_command_marker() {
    assert_eq!(
        shown("crates/x-1/a_b.rs (c, d)"),
        "crates/x-1/a_b.rs (c, d)"
    );
    assert_eq!(
        shown("a\n::set-output::x##[y]%0A\u{fc}"),
        "a???set-output??x???y??0A?"
    );
}
