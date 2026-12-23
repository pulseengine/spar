//! REQ-MODES-SMV-TRIGGERS-001, end to end through `spar modes --format smv`:
//! the trigger is a free input, the mode stays without it, and the names are
//! NuSMV identifiers.

use std::process::Command;

const MODEL: &str = "package P
public
  system S
    features
      go : in event port;
    modes
      Idle : initial mode;
      Busy : mode;
      start : Idle -[go]-> Busy;
  end S;
  system implementation S.i
  end S.i;
end P;
";

// rivet: verifies REQ-MODES-SMV-TRIGGERS-001
#[test]
fn the_export_has_the_trigger_as_an_input() {
    let dir = std::env::temp_dir().join(format!("spar_smv_triggers_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("modes.aadl");
    std::fs::write(&file, MODEL).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_spar"))
        .args(["modes", "--format", "smv", "--root", "P::S.i"])
        .arg(&file)
        .output()
        .expect("spar binary runs");
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let smv = String::from_utf8_lossy(&out.stdout);
    let code: Vec<&str> = smv
        .lines()
        .map(|l| l.split("--").next().unwrap().trim())
        .filter(|l| !l.is_empty())
        .collect();
    assert_eq!(
        code,
        [
            "MODULE modes_S_i",
            "VAR",
            "state : {Idle, Busy};",
            "IVAR",
            "go : boolean;",
            "INIT",
            "state = Idle",
            "TRANS",
            "(state = Idle & (go) & next(state) = Busy)",
            "| (state = Idle & !(go) & next(state) = Idle)",
            "| (state = Busy & next(state) = Busy)",
            "SPEC EF (state = Busy)",
            "MODULE main",
            "VAR",
            "S_i : modes_S_i;",
            "SPEC EF (S_i.state = Busy)",
        ],
        "{smv}"
    );
}
