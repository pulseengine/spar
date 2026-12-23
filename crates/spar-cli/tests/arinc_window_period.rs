//! REQ-ARINC-WINDOW-PERIOD-001, end to end through `spar analyze`: two
//! partitions of 4 ms every 5 ms need 160 % of a processor with a 10 ms frame.
//! That is an Error and exit code 1.

use std::process::Command;

/// The exit code and the output of `spar analyze` on `P::S.i` in `src`.
fn analyze(name: &str, src: &str) -> (Option<i32>, String) {
    let dir = std::env::temp_dir().join(format!("spar_window_period_{}", std::process::id()));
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
  virtual processor Part
    properties
      Period => PERIOD;
      Compute_Execution_Time => 4 ms .. 4 ms;
  end Part;
  processor Cpu
    properties
      Period => 10 ms;
  end Cpu;
  processor implementation Cpu.i
    subcomponents
      p1 : virtual processor Part;
      p2 : virtual processor Part;
  end Cpu.i;
  process Q
  end Q;
  system S
  end S;
  system implementation S.i
    subcomponents
      cpu : processor Cpu.i;
      q1 : process Q;
      q2 : process Q;
    properties
      Actual_Processor_Binding => (reference (cpu.p1)) applies to q1;
      Actual_Processor_Binding => (reference (cpu.p2)) applies to q2;
  end S.i;
end P;
";

// rivet: verifies REQ-ARINC-WINDOW-PERIOD-001
#[test]
fn an_overload_by_short_periods_fails_the_analysis() {
    for (name, period, verdict, exit) in [
        ("short.aadl", "5 ms", "time 160.0% of major", 1),
        ("frame.aadl", "10 ms", "utilization: 80.0% ", 0),
    ] {
        let (code, text) = analyze(name, &MODEL.replace("PERIOD", period));
        let found: Vec<&str> = text
            .lines()
            .filter(|l| l.contains("partition window"))
            .collect();
        assert_eq!(found.len(), 1, "{text}");
        assert!(found[0].contains(verdict), "{text}");
        assert_eq!(code, Some(exit), "{text}");
    }
}
