//! Two components around an element may both set one of its properties with
//! `applies to`. The outer one counts (AS5506 11.3), so that whoever builds a
//! subsystem in can correct it. REQ-AADL-PROPERTY-OUTER-WINS-001.

use std::fs;
use std::process::Command;

/// `S.i` holds `mid`, which holds `sub`, which holds the elements.
fn model(sub: &str, mid: &str, top: &str) -> String {
    format!(
        "package O
public
  processor Cpu
  end Cpu;
  memory Ram
    properties
      Memory_Size => 10 KByte;
  end Ram;
  thread T
    properties
      Dispatch_Protocol => Periodic;
      Period => 10 ms;
  end T;
  process P
    properties
      Data_Size => 9 KByte;
  end P;
  process implementation P.i
    subcomponents
      t : thread T;
  end P.i;
  system Sub
  end Sub;
  system implementation Sub.i
    subcomponents
      p1 : process P.i;
      p2 : process P.i;
      cpu : processor Cpu;
      m1 : memory Ram;
      m2 : memory Ram;
    properties
      Actual_Processor_Binding => (reference (cpu)) applies to p1, p2;
      Actual_Memory_Binding => (reference (m1)) applies to p1;
      Compute_Execution_Time => 1 ms .. 1 ms applies to p1.t;
      {sub}
  end Sub.i;
  system Mid
  end Mid;
  system implementation Mid.i
    subcomponents
      sub : system Sub.i;
    properties
      Period => 10 ms applies to sub.p1.t;
      {mid}
  end Mid.i;
  system S
  end S;
  system implementation S.i
    subcomponents
      mid : system Mid.i;
    properties
      Period => 10 ms applies to mid.sub.p1.t;
      {top}
  end S.i;
end O;
"
    )
}

/// Whether `spar analyze` passes the model, and what it prints.
fn analyze(name: &str, src: &str) -> (bool, String) {
    let dir = std::env::temp_dir().join(format!("spar-outer-{}-{name}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("o.aadl");
    fs::write(&file, src).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_spar"))
        .args(["analyze", "--root", "O::S.i"])
        .arg(&file)
        .output()
        .expect("spar runs");
    fs::remove_dir_all(&dir).unwrap();
    let text = String::from_utf8([out.stdout, out.stderr].concat()).unwrap();
    (out.status.success(), text)
}

const M2: &str = "Actual_Memory_Binding => (reference (m2)) applies to p2;";

fn time(ms: u32, path: &str) -> String {
    format!("Compute_Execution_Time => 1 ms .. {ms} ms applies to {path};")
}

// rivet: verifies REQ-AADL-PROPERTY-OUTER-WINS-001
#[test]
fn the_outermost_execution_time_counts() {
    let inner = format!("{M2} {}", time(2, "p2.t"));
    let load = |name: &str, mid: &str, top: &str| analyze(name, &model(&inner, mid, top));
    let (ok, text) = load("inner", "", "");
    assert!(ok && text.contains("utilization: 30.0%"), "{text}");
    let (ok, text) = load("mid", &time(20, "sub.p2.t"), "");
    assert!(!ok && text.contains("utilization 210.0%"), "{text}");
    let (ok, text) = load("top", "", &time(20, "mid.sub.p2.t"));
    assert!(!ok && text.contains("utilization 210.0%"), "{text}");
    // The top level takes back what the level below it says.
    let (ok, text) = load("both", &time(20, "sub.p2.t"), &time(3, "mid.sub.p2.t"));
    assert!(ok && text.contains("utilization: 40.0%"), "{text}");
}

// rivet: verifies REQ-AADL-PROPERTY-OUTER-WINS-001
#[test]
fn the_outer_memory_binding_counts() {
    let inner = format!("{M2} {}", time(2, "p2.t"));
    let (ok, text) = analyze("apart", &model(&inner, "", ""));
    assert!(ok, "{text}");
    let moved = "Actual_Memory_Binding => (reference (sub.m1)) applies to sub.p2;";
    let (ok, text) = analyze("moved", &model(&inner, moved, ""));
    assert!(!ok && text.contains("180.0%"), "{text}");
}

/// Of two values in one component the later one counts, as before.
// rivet: verifies REQ-AADL-PROPERTY-OUTER-WINS-001
#[test]
fn the_later_of_two_values_in_one_component_counts() {
    let twice = format!("{M2} {} {}", time(20, "p2.t"), time(2, "p2.t"));
    let (ok, text) = analyze("twice", &model(&twice, "", ""));
    assert!(ok && text.contains("utilization: 30.0%"), "{text}");
}

/// What an outer component adds comes after what is further in.
// rivet: verifies REQ-AADL-PROPERTY-OUTER-WINS-001
#[test]
fn an_outer_value_is_added_to_the_inner_list() {
    let sub = "Actual_Memory_Binding => (reference (m2)) applies to p2;";
    let inner = format!("{sub} {}", time(2, "p2.t"));
    let add = "Actual_Memory_Binding +=> (reference (sub.m1)) applies to sub.p2;";
    let (_, text) = analyze("append", &model(&inner, add, ""));
    assert!(text.contains("adds to") && text.contains("+=>"), "{text}");
    // Each reference is looked up where it was written, or the list is refused.
    assert!(!text.contains("there is no 'm2'"), "{text}");
    // Two values of one component go together.
    let both = format!("{sub} Actual_Memory_Binding +=> (reference (m1)) applies to p2;");
    let (_, text) = analyze(
        "append-one",
        &model(&format!("{both} {}", time(2, "p2.t")), "", ""),
    );
    assert!(!text.contains("from another component"), "{text}");
}

/// A constant value cannot be replaced from outside, and trying is an error.
// rivet: verifies REQ-AADL-PROPERTY-OUTER-WINS-001
#[test]
fn a_constant_value_stays() {
    let constant = time(2, "p2.t").replace("=>", "=> constant");
    let inner = format!("{M2} {constant}");
    let (ok, text) = analyze("constant", &model(&inner, "", &time(20, "mid.sub.p2.t")));
    assert!(!ok && text.contains("is constant further in"), "{text}");
    assert!(text.contains("utilization: 30.0%"), "{text}");
}
