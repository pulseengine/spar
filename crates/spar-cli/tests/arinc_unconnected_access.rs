//! REQ-ARINC-ISOLATION-ORDER-001, end to end through `spar analyze`: two
//! partitions that share data through an access feature that nothing outside is
//! connected to are an Error and exit code 1.

use std::process::Command;

/// The exit code and the output of `spar analyze` on `P::S.i` in `src`.
fn analyze(name: &str, src: &str) -> (Option<i32>, String) {
    let dir = std::env::temp_dir().join(format!("spar_unconnected_access_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(name);
    std::fs::write(&file, src).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_spar"))
        .args(["analyze", "--root", "P::S.i"])
        .arg(&file)
        .output()
        .expect("spar binary runs");
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    assert!(text.contains("Instantiated P::S.i"), "{text}");
    (out.status.code(), text)
}

const MODEL: &str = "package P
public
  data Buf
  end Buf;
  virtual processor Part
  end Part;
  processor Cpu
  end Cpu;
  processor implementation Cpu.i
    subcomponents
      p1 : virtual processor Part;
      p2 : virtual processor Part;
  end Cpu.i;
  process Q
    features
      acc : requires data access Buf;
  end Q;
  process implementation Q.i
  end Q.i;
  system W
    features
      acc : requires data access Buf;
  end W;
  system implementation W.i
    subcomponents
      q : process Q.i;
      r : process Q.i;
    connections
      c1 : data access acc <-> q.acc;
      c2 : data access acc <-> r.acc;
  end W.i;
  system S
  end S;
  system implementation S.i
    subcomponents
      cpu : processor Cpu.i;
      a : system W.i;
    properties
      Actual_Processor_Binding => (reference (cpu.p1)) applies to a.q;
      Actual_Processor_Binding => (reference (cpu.p2)) applies to a.r;
  end S.i;
end P;
";

// rivet: verifies REQ-ARINC-ISOLATION-ORDER-001
#[test]
fn data_behind_an_unconnected_feature_fails_the_analysis() {
    let (code, text) = analyze("unconnected.aadl", MODEL);
    let found: Vec<&str> = text
        .lines()
        .filter(|l| l.contains("ARINC-PARTITION-ISOLATION"))
        .collect();
    assert_eq!(found.len(), 1, "{text}");
    assert!(found[0].contains("[ERROR]"), "{text}");
    assert!(found[0].contains("system 'a' is shared"), "{text}");
    assert_eq!(code, Some(1), "{text}");
}
