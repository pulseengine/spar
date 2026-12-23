//! `spar verify` reports a name that does not exist.
//!
//! A requirement passes when no more than `max_count` diagnostics carry its
//! `analysis` name. A name no analysis has (`arinc_653` for `arinc653`)
//! is an error with exit 1, in a requirement and in `analysis('...')` of an
//! assertion. So is a `--root` that names no implementation.
//!
//! NON-VACUITY: the accepting tests run the same model and the same commands
//! with names that exist, so a build that refused everything fails them. The
//! names of the checks that are not registered passes are shown to match a
//! diagnostic, not only to be accepted.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const MODEL: &str = r#"package Names
public
  thread Worker
    properties
      Period => 10 ms;
  end Worker;

  process App
  end App;

  process implementation App.i
    subcomponents
      w : thread Worker;
  end App.i;

  system Top
  end Top;

  system implementation Top.i
    subcomponents
      app : process App.i;
  end Top.i;
end Names;
"#;

const ROOT: &str = "Names::Top.i";

/// One finding of each check that runs on the ItemTree and is not a registered
/// pass: a repeated feature (naming), a process extending a thread
/// (extends_rules), a subprogram in a system (category_check) and a property
/// set nobody declares (property_sets).
const TREE_FINDINGS: &str = r#"package Tree
public
  thread T
    features
      p : in data port;
      p : in data port;
    properties
      No_Such_Set::Foo => 3;
  end T;

  process E extends T
  end E;

  subprogram Sub
  end Sub;

  system S
  end S;

  system implementation S.i
    subcomponents
      sub1 : subprogram Sub;
  end S.i;
end Tree;
"#;

const TREE_ROOT: &str = "Tree::S.i";

/// `(exit_code, stdout, stderr)` of `spar verify --format F --root R` on
/// `model` and `requirements`, written to a directory of their own per `tag`.
fn verify(
    tag: &str,
    format: &str,
    root: &str,
    model: &str,
    requirements: &str,
) -> (i32, String, String) {
    let dir = std::env::temp_dir().join(format!(
        "spar-verify-names-{}-{tag}-{format}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    let aadl = dir.join("model.aadl");
    let toml = dir.join("requirements.toml");
    fs::write(&aadl, model).expect("write model");
    fs::write(&toml, requirements).expect("write requirements");
    let out = Command::new(env!("CARGO_BIN_EXE_spar"))
        .args(["verify", "--format", format, "--root", root])
        .arg(&toml)
        .arg(&aadl)
        .output()
        .expect("spar binary runs");
    let _ = fs::remove_dir_all(&dir);
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn requirement(id: &str, analysis: &str, severity: &str, max_count: usize) -> String {
    format!(
        "[[requirement]]\nid = \"{id}\"\nanalysis = \"{analysis}\"\nseverity = \"{severity}\"\nmax_count = {max_count}\n\n"
    )
}

fn assertion(id: &str, check: &str) -> String {
    format!("[[assertion]]\nid = \"{id}\"\ncheck = \"{check}\"\n\n")
}

/// The run was refused: exit 1, nothing on stdout, no verdict on stderr.
fn assert_refused(format: &str, run: &(i32, String, String)) {
    let (code, stdout, stderr) = run;
    assert_eq!(*code, 1, "--format {format}: {stdout}\n{stderr}");
    assert!(stdout.is_empty(), "--format {format}: stdout: {stdout}");
    assert!(
        !stderr.contains("PASS") && !stderr.contains("Results:"),
        "--format {format}: a verdict was printed: {stderr}"
    );
}

/// Verify one requirement per name, none of which can fail, and expect exit 0
/// with every one of them in the report.
fn assert_accepted(tag: &str, names: &BTreeSet<String>) {
    let requirements: String = names
        .iter()
        .map(|n| requirement(&format!("R-{n}"), n, "info", 100_000))
        .collect();
    let (code, stdout, stderr) = verify(tag, "json", ROOT, MODEL, &requirements);
    assert_eq!(code, 0, "a name that exists was refused: {stderr}");
    let report: serde_json::Value = serde_json::from_str(&stdout).expect("JSON report");
    assert_eq!(report["passed"], names.len(), "{stdout}");
}

// rivet: verifies REQ-VERIFY-UNKNOWN-NAMES-001
#[test]
fn a_misspelled_analysis_in_a_requirement_is_an_error() {
    // The first entry is right: one good requirement must not hide the other.
    let requirements = requirement("R-GOOD", "arinc653", "error", 0)
        + &requirement("R-TYPO", "arinc_653", "error", 0);
    for format in ["text", "json"] {
        let run = verify("req-typo", format, ROOT, MODEL, &requirements);
        assert_refused(format, &run);
        let stderr = &run.2;
        assert!(
            stderr.contains("requirement 'R-TYPO' names an unknown analysis 'arinc_653'"),
            "{stderr}"
        );
        assert!(!stderr.contains("R-GOOD"), "{stderr}");
        // The list of valid names holds the one that was meant.
        assert!(
            stderr.lines().any(|line| line.trim() == "arinc653"),
            "{stderr}"
        );
    }
}

// rivet: verifies REQ-VERIFY-UNKNOWN-NAMES-001
#[test]
fn a_misspelled_analysis_in_an_assertion_is_an_error() {
    let checks = [
        "analysis('arinc_653').diagnostics.none(severity == 'error')",
        "analysis('arinc_653').count() == 0",
    ];
    for (i, check) in checks.iter().enumerate() {
        for format in ["text", "json"] {
            let tag = format!("assert-typo-{i}");
            let run = verify(&tag, format, ROOT, MODEL, &assertion("A-TYPO", check));
            assert_refused(format, &run);
            assert!(
                run.2
                    .contains("assertion 'A-TYPO' names an unknown analysis 'arinc_653'"),
                "{}",
                run.2
            );
        }
    }
}

// rivet: verifies REQ-VERIFY-UNKNOWN-NAMES-001
#[test]
fn every_unknown_name_is_reported_in_one_run() {
    let requirements = requirement("R1", "latencies", "error", 0)
        + &requirement("R2", "Latency", "error", 0)
        + &assertion("A1", "analysis('schedule').count() == 0");
    let run = verify("all-typos", "text", ROOT, MODEL, &requirements);
    assert_refused("text", &run);
    for wanted in [
        "'R1'",
        "'latencies'",
        "'R2'",
        "'Latency'",
        "'A1'",
        "'schedule'",
    ] {
        assert!(run.2.contains(wanted), "{wanted} missing: {}", run.2);
    }
}

// rivet: verifies REQ-VERIFY-UNKNOWN-NAMES-001
#[test]
fn an_unknown_root_is_an_error_before_anything_is_evaluated() {
    let requirements = requirement("R1", "arinc653", "error", 0);
    for format in ["text", "json"] {
        let run = verify("root-typo", format, "Names::Typo.i", MODEL, &requirements);
        assert_refused(format, &run);
        let stderr = &run.2;
        assert!(
            stderr.contains("cannot instantiate root 'Names::Typo.i'"),
            "{stderr}"
        );
        assert!(stderr.contains(ROOT), "no candidates listed: {stderr}");
        assert!(!stderr.contains("Instantiated"), "{stderr}");
    }
}

// rivet: verifies REQ-VERIFY-UNKNOWN-NAMES-001
#[test]
fn names_that_exist_still_pass_in_text_and_json() {
    // `has('...')` takes a string too, and it is not an analysis name.
    let requirements = requirement("R1", "arinc653", "error", 0)
        + &assertion("A1", "analysis('scheduling').count() >= 0")
        + &assertion(
            "A2",
            "components.where(category == 'thread').all(has('Period'))",
        );
    let (code, stdout, stderr) = verify("good", "text", ROOT, MODEL, &requirements);
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains("Results: 3 passed, 0 failed"), "{stderr}");

    let (code, stdout, stderr) = verify("good", "json", ROOT, MODEL, &requirements);
    assert_eq!(code, 0, "{stderr}");
    let report: serde_json::Value = serde_json::from_str(&stdout).expect("JSON report");
    assert_eq!(report["passed"], 3, "{stdout}");
}

// rivet: verifies REQ-VERIFY-UNKNOWN-NAMES-001
#[test]
fn every_registered_analysis_is_accepted() {
    let mut runner = spar_analysis::AnalysisRunner::new();
    runner.register_all();
    let names: BTreeSet<String> = runner.names().into_iter().map(String::from).collect();
    assert_eq!(names.len(), runner.count(), "two passes share a name");
    assert_accepted("registered", &names);
}

// rivet: verifies REQ-VERIFY-UNKNOWN-NAMES-001
#[test]
fn the_checks_that_are_not_registered_passes_are_accepted_and_match() {
    let names = ["category_check", "extends_rules", "naming", "property_sets"];
    let requirements: String = names.iter().map(|n| requirement(n, n, "info", 0)).collect();
    let (code, stdout, stderr) = verify("tree", "json", TREE_ROOT, TREE_FINDINGS, &requirements);
    assert_eq!(code, 1, "{stderr}");
    let report: serde_json::Value = serde_json::from_str(&stdout).expect("JSON report");
    // Each requirement FAILS on a diagnostic of that name: the name is real.
    assert_eq!(report["failed"], names.len(), "{stdout}");
}

/// Every `.md` file under `dir`.
fn markdown(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read docs directory") {
        let path = entry.expect("directory entry").path();
        if path.is_dir() {
            markdown(&path, out);
        } else if path.extension().is_some_and(|e| e == "md") {
            out.push(path);
        }
    }
}

// rivet: verifies REQ-VERIFY-UNKNOWN-NAMES-001
#[test]
fn every_name_in_the_docs_and_the_repo_requirement_files_is_accepted() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = vec![repo.join("README.md")];
    markdown(&repo.join("docs"), &mut files);

    let mut names = BTreeSet::new();
    for file in &files {
        let text = fs::read_to_string(file).expect("read documentation");
        for (open, close) in [("analysis = \"", '"'), ("analysis('", '\'')] {
            for rest in text.split(open).skip(1) {
                if let Some((name, _)) = rest.split_once(close) {
                    names.insert(name.to_string());
                }
            }
        }
    }
    // docs/plans/2026-03-20-v030-architecture-reasoning-design.md uses these.
    assert!(
        names.contains("scheduling") && names.contains("latency"),
        "the scan found no documented names: {names:?}"
    );
    // The repo's requirement files are inline in feature_group_endpoint.rs,
    // load_refuses_parse_errors.rs and the unit tests of src/verify.rs.
    names.extend(["completeness", "scheduling", "latency", "connectivity"].map(String::from));
    assert_accepted("documented", &names);
}

/// A root that exists but is over the instance limit is not an unknown root.
// rivet: verifies REQ-VERIFY-UNKNOWN-NAMES-001
#[test]
fn a_model_over_the_instance_limit_is_not_an_unknown_root() {
    let model = "\
package Big
public
  device D
  end D;
  system Mid
  end Mid;
  system implementation Mid.i
    subcomponents
      d : device D [1000];
  end Mid.i;
  system Top
  end Top;
  system implementation Top.i
    subcomponents
      m : system Mid.i [501];
  end Top.i;
end Big;
";
    let requirements = requirement("R1", "scheduling", "error", 0);
    let limit = spar_hir_def::instance::DEFAULT_MAX_INSTANCES;
    let expected = format!("more than {limit} instances");
    for format in ["text", "json"] {
        let run = verify("over-limit", format, "Big::Top.i", model, &requirements);
        assert_refused(format, &run);
        assert!(run.2.contains(&expected), "{}", run.2);
        assert!(!run.2.contains("cannot instantiate root"), "{}", run.2);
    }
}
