//! REQ-ARINC-ISOLATION-ORDER-001, end to end through `spar analyze`: data
//! shared by two partitions is an Error and exit code 1, whichever end of the
//! inner access connection is written first. The single cases are unit tests of spar-analysis.

use std::process::Command;

/// The exit code and the output of `spar analyze` on `P::S.i` in `src`.
fn analyze(name: &str, src: &str) -> (Option<i32>, String) {
    let dir = std::env::temp_dir().join(format!("spar_isolation_order_{}", std::process::id()));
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
    connections
      c : data access INNER;
  end W.i;
  system S
  end S;
  system implementation S.i
    subcomponents
      cpu : processor Cpu.i;
      shared : data Buf;
      a : system W.i;
      b : system W.i;
    connections
      x1 : data access shared <-> a.acc;
      x2 : data access shared <-> b.acc;
    properties
      Actual_Processor_Binding => (reference (cpu.p1)) applies to a.q;
      Actual_Processor_Binding => (reference (cpu.p2)) applies to b.q;
  end S.i;
end P;
";

// rivet: verifies REQ-ARINC-ISOLATION-ORDER-001
#[test]
fn shared_data_fails_the_analysis_in_both_orders() {
    for (name, inner) in [
        ("same.aadl", "acc <-> q.acc"),
        ("reversed.aadl", "q.acc <-> acc"),
    ] {
        let (code, text) = analyze(name, &MODEL.replace("INNER", inner));
        let found: Vec<&str> = text
            .lines()
            .filter(|l| l.contains("ARINC-PARTITION-ISOLATION"))
            .collect();
        assert_eq!(found.len(), 1, "{inner}: {text}");
        assert!(found[0].contains("[ERROR]"), "{inner}: {text}");
        assert!(found[0].contains("data 'shared' is shared"), "{text}");
        assert_eq!(code, Some(1), "{inner}: {text}");
    }
}
