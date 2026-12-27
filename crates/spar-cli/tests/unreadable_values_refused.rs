//! A command that produces a result refuses a model with a property value that
//! spar cannot read: exit 1, the value on stderr, nothing on stdout. `analyze`
//! reports the same value as an error.

use std::path::PathBuf;
use std::process::{Command, Output};

/// `Period` and `Memory_Size` are what the commands below read.
fn model(period: &str) -> String {
    format!(
        "package T\npublic\n\
         processor Cpu\nproperties\nScheduling_Protocol => (RMS);\nend Cpu;\n\
         memory Ram\nproperties\nBase_Address => 4096;\nMemory_Size => 64 KByte;\nend Ram;\n\
         thread W\nproperties\nDispatch_Protocol => Periodic;\nPeriod => {period};\n\
         Compute_Execution_Time => 1 ms;\nend W;\n\
         process P\nend P;\n\
         process implementation P.i\nsubcomponents\nt : thread W;\nend P.i;\n\
         system S\nend S;\n\
         system implementation S.i\nsubcomponents\n\
         cpu : processor Cpu;\ncpu2 : processor Cpu;\nram : memory Ram;\np : process P.i;\n\
         properties\nActual_Processor_Binding => (reference (cpu)) applies to p.t;\n\
         end S.i;\nend T;\n"
    )
}

const REQUIREMENTS: &str = "[[assertion]]\nid = \"A-1\"\ndescription = \"a thread\"\n\
                            check = \"components.where(category == 'thread').count() == 1\"\n";

struct Dir(PathBuf);

impl Dir {
    /// A folder with the readable model in `good/` and the other in `bad/`.
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("spar-refuse-{name}-{}", std::process::id()));
        for (part, period) in [("good", "10 ms"), ("bad", "10 msx")] {
            std::fs::create_dir_all(dir.join(part)).unwrap();
            std::fs::write(dir.join(part).join("m.aadl"), model(period)).unwrap();
        }
        std::fs::write(dir.join("req.toml"), REQUIREMENTS).unwrap();
        Dir(dir)
    }

    /// Run spar in the folder; `MODEL` stands for the model of `part`.
    fn spar(&self, args: &str, part: &str) -> Output {
        let model = format!("{part}/m.aadl");
        let args = args
            .split(' ')
            .map(|a| if a == "MODEL" { &model } else { a });
        let mut command = Command::new(env!("CARGO_BIN_EXE_spar"));
        command.args(args).current_dir(&self.0).output().unwrap()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `args` works on the readable model and is refused on the other.
fn refuses(name: &str, args: &str) {
    let dir = Dir::new(name);
    let good = dir.spar(args, "good");
    let stderr = String::from_utf8_lossy(&good.stderr);
    assert!(good.status.success(), "{args}: {stderr}");
    refused(&dir.spar(args, "bad"), args);
}

fn refused(out: &Output, args: &str) {
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{args}: {stderr}");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "", "{args}");
    for part in ["Period", "'10 msx'", "expected a time", "S.i/p/t"] {
        assert!(stderr.contains(part), "{args}: no {part} in {stderr}");
    }
}

#[test]
fn verify_refuses() {
    refuses("verify", "verify --root T::S.i req.toml MODEL");
}

#[test]
fn allocate_refuses() {
    refuses("allocate", "allocate --root T::S.i MODEL");
}

#[test]
fn moves_refuse() {
    let move_t = "moves verify --root T::S.i --component t --to cpu2 MODEL";
    refuses("moves-verify", move_t);
    refuses(
        "moves-enumerate",
        "moves enumerate --root T::S.i --component t MODEL",
    );
}

#[test]
fn emit_refuses_in_every_format() {
    for format in ["mermaid", "constants", "linker"] {
        let args = format!("emit --format {format} --root T::S.i MODEL");
        refuses(&format!("emit-{format}"), &args);
    }
    // These two formats need more than this model holds, so only the refusal,
    // which comes before they look.
    for format in ["zwinger-profile --session s", "architecture-v1"] {
        let args = format!("emit --format {format} --root T::S.i MODEL");
        refused(&Dir::new("emit-other").spar(&args, "bad"), &args);
    }
}

#[test]
fn codegen_refuses_and_writes_nothing() {
    let args = "codegen --root T::S.i --output out MODEL";
    let dir = Dir::new("codegen");
    refused(&dir.spar(args, "bad"), args);
    assert!(!dir.0.join("out").exists());
    assert!(dir.spar(args, "good").status.success());
    assert!(dir.0.join("out").exists());
}

/// Either side may be the one spar cannot read.
#[test]
fn diff_refuses_both_sides() {
    let dir = Dir::new("diff");
    for (old, new) in [("good", "bad"), ("bad", "good")] {
        let args = format!("diff --root T::S.i --old {old} --new {new}");
        refused(&dir.spar(&args, "good"), &args);
    }
    let same = dir.spar("diff --root T::S.i --old good --new good", "good");
    assert!(same.status.success());
}

#[test]
fn analyze_reports_it_as_an_error() {
    let dir = Dir::new("analyze");
    assert!(
        dir.spar("analyze --root T::S.i MODEL", "good")
            .status
            .success()
    );
    let bad = dir.spar("analyze --root T::S.i MODEL", "bad");
    assert_eq!(bad.status.code(), Some(1));
    let text = String::from_utf8_lossy(&bad.stderr) + String::from_utf8_lossy(&bad.stdout);
    let lines: Vec<_> = text
        .lines()
        .filter(|l| l.contains("property_values"))
        .collect();
    assert_eq!(lines.len(), 1, "{text}");
    assert!(lines[0].contains("[ERROR]") && lines[0].contains("'10 msx'"));
}

#[test]
fn a_size_of_more_than_64_bits_is_an_error() {
    let dir = Dir::new("size");
    for (size, code) in [("4 Bytes", 0), ("3000000 TByte", 1)] {
        let data = format!("data D\nproperties\nData_Size => {size};\nend D;\nend T;");
        let more = "end W;\nthread V\nfeatures\no : out data port D;\nend V;\n";
        let text = model("10 ms")
            .replace("end W;\n", more)
            .replace("t : thread W;", "t : thread W;\nv : thread V;")
            .replace("applies to p.t;", "applies to p.t, p.v;")
            .replace("end T;", &data);
        std::fs::write(dir.0.join("good/m.aadl"), text).unwrap();
        let out = dir.spar("analyze --root T::S.i MODEL", "good");
        let said = String::from_utf8([out.stdout, out.stderr].concat()).unwrap();
        assert_eq!(out.status.code(), Some(code), "{size}: {said}");
        let names_it = said.contains("cannot read 'Data_Size => 3000000 TByte'");
        assert_eq!(names_it, code == 1, "{size}: {said}");
    }
}
