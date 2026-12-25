//! `Timing_Properties::Period` and `Period` name one property. A later value
//! counts however each of the two is written (REQ-AADL-PROPERTY-ONE-NAME-001).

use std::path::PathBuf;
use std::process::{Command, Output};

/// `t` needs `1 ms` in its type, and `LATER` states another time.
const MODEL: &str = "package T
public
  with Timing_Properties, Deployment_Properties, Memory_Properties;
  processor Cpu
    properties
      Scheduling_Protocol => (RMS);
  end Cpu;
  memory Ram
    properties
      BASE => 16#1000#;
      Memory_Size => 4 KByte;
  end Ram;
  thread W
    properties
      Dispatch_Protocol => Periodic;
      Period => 10 ms;
      EXEC => 1 ms .. 1 ms;
  end W;
  thread V extends W
    IN_EXTENSION
  end V;
  process P
  end P;
  process implementation P.i
    subcomponents
      t : thread V IN_SUBCOMPONENT;
  end P.i;
  system S
  end S;
  system implementation S.i
    subcomponents
      cpu : processor Cpu;
      ram : memory Ram { LATER_BASE => 16#8000#; };
      p : process P.i;
    properties
      Actual_Processor_Binding => (reference (cpu)) applies to p;
      IN_CONTAINED
  end S.i;
end T;
";

fn run(args: &[&str], name: &str, source: &str) -> Output {
    let file = format!("spar-one-name-{}-{name}.aadl", std::process::id());
    let path: PathBuf = std::env::temp_dir().join(file);
    std::fs::write(&path, source).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_spar"))
        .args(args)
        .args(["--root", "T::S.i"])
        .arg(&path)
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&path);
    out
}

/// The model with the two times and the two addresses named as given, and the
/// later time in `place`.
fn model(first: &str, later: &str, place: &str) -> String {
    let exec = format!("{later}Compute_Execution_Time => 1 ms .. 20 ms");
    let mut source = MODEL.to_owned();
    for (at, text) in [
        ("IN_EXTENSION", format!("properties {exec};")),
        ("IN_SUBCOMPONENT", format!("{{ {exec}; }}")),
        ("IN_CONTAINED", format!("{exec} applies to p.t;")),
    ] {
        source = source.replace(at, if at == place { &text } else { "" });
    }
    let set = |s: &str| {
        if s.is_empty() {
            ""
        } else {
            "Memory_Properties::"
        }
    };
    source
        .replace("LATER_BASE", &format!("{}Base_Address", set(later)))
        .replace("BASE", &format!("{}Base_Address", set(first)))
        .replace("EXEC", &format!("{first}Compute_Execution_Time"))
}

const NAMES: [(&str, &str); 4] = [
    ("Timing_Properties::", ""),
    ("", "Timing_Properties::"),
    ("Timing_Properties::", "Timing_Properties::"),
    ("", ""),
];

// rivet: verifies REQ-AADL-PROPERTY-ONE-NAME-001
#[test]
fn a_later_execution_time_counts_with_and_without_the_set() {
    for (n, (first, later)) in NAMES.iter().enumerate() {
        for place in ["IN_EXTENSION", "IN_SUBCOMPONENT", "IN_CONTAINED"] {
            let source = model(first, later, place);
            let out = run(&["analyze"], &format!("{n}-{place}"), &source);
            let text = String::from_utf8_lossy(&out.stderr);
            let case = format!("{first:?} then {later:?}, {place}: {text}");
            assert_eq!(out.status.code(), Some(1), "{case}");
            assert!(text.contains("utilization 200.0%"), "{case}");
            assert!(text.contains("misses deadline"), "{case}");
        }
        // Without a later value it fits.
        let source = model(first, later, "NOWHERE");
        let out = run(&["analyze"], &format!("{n}-fits"), &source);
        assert_eq!(out.status.code(), Some(0), "{first:?}");
    }
}

// rivet: verifies REQ-AADL-PROPERTY-ONE-NAME-001
#[test]
fn a_later_address_counts_with_and_without_the_set() {
    for (n, (first, later)) in NAMES.iter().enumerate() {
        let source = model(first, later, "NOWHERE");
        let args = ["emit", "--format", "linker"];
        let out = run(&args, &format!("{n}-linker"), &source);
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            text.contains("ORIGIN = 0x00008000"),
            "{first:?} then {later:?}: {text}"
        );
    }
}
