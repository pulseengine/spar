//! No command gives a result for a model that spar could not build or read
//! completely. REQ-CLI-NO-RESULT-FOR-INCOMPLETE-MODEL-001.
//!
//! The commands come from `spar --help`, which is printed from the table that
//! dispatches them. A new command fails [`every_command_is_here`] until it is
//! in one of the two lists below.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The arguments of every command that builds an instance of an AADL model.
/// `FILE`, `OTHER`, `REQS`, `TRACE` and `OUT` stand for paths.
const ON_AN_INSTANCE: &[&[&str]] = &[
    &["instance", "--root", "M::S.i", "FILE"],
    &["instance", "--root", "M::S.i", "--format", "json", "FILE"],
    &["instance", "--root", "M::S.i", "--analyze", "FILE"],
    &["instance", "--root", "M::S.i", "--explain", "p", "FILE"],
    &["analyze", "--root", "M::S.i", "FILE"],
    &["analyze", "--root", "M::S.i", "--format", "json", "FILE"],
    &["analyze", "--root", "M::S.i", "--format", "sarif", "FILE"],
    &["analyze", "--root", "M::S.i", "--per-som", "FILE"],
    &["allocate", "--root", "M::S.i", "FILE"],
    &["allocate", "--root", "M::S.i", "--format", "json", "FILE"],
    &[
        "diff", "--root", "M::S.i", "--old", "GOOD_DIR", "--new", "DIR",
    ],
    &[
        "diff", "--root", "M::S.i", "--old", "DIR", "--new", "GOOD_DIR",
    ],
    &["modes", "--root", "M::S.i", "FILE"],
    &["modes", "--root", "M::S.i", "--format", "smv", "FILE"],
    &["modes", "--root", "M::S.i", "--format", "dot", "FILE"],
    &["emit", "--root", "M::S.i", "FILE"],
    &[
        "emit",
        "--root",
        "M::S.i",
        "--format",
        "mermaid-class",
        "FILE",
    ],
    &["render", "--root", "M::S.i", "FILE"],
    &["render", "--root", "M::S.i", "-o", "OUT", "FILE"],
    &["verify", "--root", "M::S.i", "REQS", "FILE"],
    &[
        "verify", "--root", "M::S.i", "--format", "json", "REQS", "FILE",
    ],
    &["codegen", "--root", "M::S.i", "--output", "OUT", "FILE"],
    &["codegen", "--root", "M::S.i", "--dry-run", "FILE"],
    &[
        "moves",
        "verify",
        "--root",
        "M::S.i",
        "--component",
        "p.t",
        "--to",
        "cpu2",
        "FILE",
    ],
    &[
        "moves",
        "enumerate",
        "--root",
        "M::S.i",
        "--component",
        "p.t",
        "FILE",
    ],
    &[
        "insight",
        "verify-trace",
        "--root",
        "M::S.i",
        "--trace",
        "TRACE",
        "FILE",
    ],
];

/// Refused like the others, but they have to be asked for in another way, or
/// need more of a model than the good one here has.
const NOT_RUN_FOR_THE_GOOD_MODEL: &[&[&str]] = &[
    &["emit", "--root", "M::S.i", "--format", "constants", "FILE"],
    &["emit", "--root", "M::S.i", "--format", "linker", "FILE"],
    &[
        "emit",
        "--root",
        "M::S.i",
        "--format",
        "architecture-v1",
        "FILE",
    ],
    &[
        "emit",
        "--root",
        "M::S.i",
        "--format",
        "zwinger-profile",
        "--session",
        "p",
        "FILE",
    ],
];

/// The commands that build no instance, each with what it reads instead.
const WITHOUT_AN_INSTANCE: &[(&str, &str)] = &[
    ("parse", "the text of a file"),
    ("items", "the declarations of a file"),
    ("sysml2", "SysML v2"),
    ("extract", "SysML v2"),
    ("generate", "rivet artifacts"),
    ("dbc", "a CAN database"),
    ("lsp", "an editor; it shows the errors of the files"),
    ("mcp", "requests; its tools are tested in spar-mcp"),
];

/// Everything in the first two lists shows the model, right or wrong, and
/// says that it is wrong.
const SHOW_IT_ANYWAY: &[&str] = &["analyze", "instance"];

fn model(thread: &str, period: &str) -> String {
    format!(
        "package M
public
  processor Cpu
  end Cpu;
  thread T
    properties
      Dispatch_Protocol => Periodic;
      Period => {period};
      Deadline => 10 ms;
      Compute_Execution_Time => 1 ms .. 1 ms;
  end T;
  process P
  end P;
  process implementation P.i
    subcomponents
      t : thread T;
      u : thread {thread};
  end P.i;
  system S
  end S;
  system implementation S.i
    subcomponents
      cpu : processor Cpu;
      cpu2 : processor Cpu;
      p : process P.i;
    properties
      Actual_Processor_Binding => (reference (cpu)) applies to p;
  end S.i;
end M;
"
    )
}

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("spar-gate-{}-{name}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        for sub in ["model", "good"] {
            fs::create_dir(dir.join(sub)).unwrap();
        }
        fs::write(dir.join("good/m.aadl"), model("T", "10 ms")).unwrap();
        fs::write(dir.join("trace.txt"), "").unwrap();
        let reqs = "[[requirement]]\nid = \"R\"\ndescription = \"d\"\nanalysis = \"rta\"\n\
                    severity = \"error\"\nmax_count = 0\n";
        fs::write(dir.join("reqs.toml"), reqs).unwrap();
        Self(dir)
    }

    fn run(&self, args: &[&str], model: &str) -> Output {
        fs::write(self.0.join("model/m.aadl"), model).unwrap();
        let path = |sub: &str| self.0.join(sub).to_str().unwrap().to_string();
        let args = args.iter().map(|arg| match *arg {
            "FILE" => path("model/m.aadl"),
            "DIR" => path("model"),
            "GOOD_DIR" => path("good"),
            "REQS" => path("reqs.toml"),
            "TRACE" => path("trace.txt"),
            // A file for one command and a folder for the other.
            "OUT" => path(&format!("out-{}", args[0])),
            arg => arg.to_string(),
        });
        Command::new(env!("CARGO_BIN_EXE_spar"))
            .args(args)
            .current_dir(&self.0)
            .output()
            .expect("spar runs")
    }

    fn out(&self, command: &str) -> PathBuf {
        self.0.join(format!("out-{command}"))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn exists(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

fn commands_in_help() -> Vec<String> {
    let help = Command::new(env!("CARGO_BIN_EXE_spar"))
        .arg("--help")
        .output()
        .expect("spar runs");
    let text = String::from_utf8([help.stdout, help.stderr].concat()).unwrap();
    let list = text.lines().skip_while(|l| !l.starts_with("Commands:"));
    let list = list.skip(1).take_while(|l| !l.trim().is_empty());
    list.filter_map(|l| l.split_whitespace().next().map(str::to_string))
        .collect()
}

// rivet: verifies REQ-CLI-NO-RESULT-FOR-INCOMPLETE-MODEL-001
#[test]
fn every_command_is_here() {
    let commands = commands_in_help();
    assert!(commands.len() > 15, "the help lists commands: {commands:?}");
    for command in commands {
        let with = ON_AN_INSTANCE.iter().any(|args| args[0] == command);
        let without = WITHOUT_AN_INSTANCE.iter().any(|(c, _)| *c == command);
        assert!(
            with != without,
            "'{command}' has to be in one of the two lists: does it refuse a model that spar \
             cannot build completely?"
        );
    }
}

// rivet: verifies REQ-CLI-NO-RESULT-FOR-INCOMPLETE-MODEL-001
#[test]
fn a_complete_model_gets_a_result() {
    let folder = Folder::new("good");
    for args in ON_AN_INSTANCE {
        let out = folder.run(args, &model("T", "10 ms"));
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{args:?}: {stderr}");
        if args.contains(&"OUT") {
            assert!(exists(&folder.out(args[0])), "{args:?} writes its output");
        }
    }
}

// rivet: verifies REQ-CLI-NO-RESULT-FOR-INCOMPLETE-MODEL-001
#[test]
fn an_incomplete_model_gets_none() {
    let folder = Folder::new("bad");
    let cases = [
        ("a missing part", model("Nope", "10 ms"), "Nope"),
        ("an unreadable value", model("T", "10 kg"), "Period"),
    ];
    for (case, model, named) in &cases {
        for args in ON_AN_INSTANCE.iter().chain(NOT_RUN_FOR_THE_GOOD_MODEL) {
            let out = folder.run(args, model);
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert_eq!(out.status.code(), Some(1), "{case}: {args:?}: {stderr}");
            let text = format!("{stdout}{stderr}");
            assert!(text.contains(named), "{case}: {args:?} names it: {text}");
            if !SHOW_IT_ANYWAY.contains(&args[0]) {
                assert_eq!(stdout, "", "{case}: {args:?} prints no result");
                assert!(
                    !exists(&folder.out(args[0])),
                    "{case}: {args:?} writes nothing"
                );
            }
        }
    }
}

/// Two threads need 6 ms in every 10 ms. The second one is ready after 12 ms,
/// which is too late, so the one requirement of the file fails. Without the
/// second one the first is in time, and `verify` may not judge the rest.
// rivet: verifies REQ-CLI-NO-RESULT-FOR-INCOMPLETE-MODEL-001
#[test]
fn verify_does_not_judge_what_is_left_of_a_model() {
    let folder = Folder::new("left");
    let verify = |thread: &str| {
        let model = model(thread, "10 ms").replace("1 ms .. 1 ms", "6 ms .. 6 ms");
        let out = folder.run(&["verify", "--root", "M::S.i", "REQS", "FILE"], &model);
        let text = String::from_utf8([out.stdout, out.stderr].concat()).unwrap();
        (out.status.code(), text)
    };
    let (code, text) = verify("T");
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("0 passed, 1 failed"), "{text}");
    let (code, text) = verify("Tt");
    assert_eq!(code, Some(1), "{text}");
    assert!(
        text.contains("Cannot verify") && !text.contains("passed"),
        "{text}"
    );
}
