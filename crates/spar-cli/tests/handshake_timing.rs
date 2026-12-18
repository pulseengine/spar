//! spar#749 (b): the per-obligation timing check, Safety Handshakes
//! (arXiv 2612.27056) Eq. 3:
//!
//!   Check_Period + Monitor_Latency + Decision_Time + Comms_Time
//!     + Actuation_Time + Recovery_Time + Margin <= Time_To_Irrecoverable
//!
//! declared as `Spar_Handshake::*` on a component, or with an end-to-end
//! flow's computed worst case standing for the first five terms.
//! REQ-HANDSHAKE-TIMING-001.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

/// A guardian whose seven terms are given by `terms` (AADL property lines)
/// and a reaction flow `react` of two threads (each 1 ms .. 2 ms, period
/// 10 ms: worst case 2 + 10 + 2 = 14 ms) whose property block is `flow_props`.
fn model(terms: &str, flow_props: &str) -> String {
    format!(
        r#"package Hs
public
  thread T
    features
      i : in data port;
      o : out data port;
    flows
      f : flow path i -> o;
    properties
      Compute_Execution_Time => 1 ms .. 2 ms;
      Period => 10 ms;
  end T;
  abstract Guardian
  end Guardian;
  process P
  end P;
  process implementation P.impl
    subcomponents
      mon : thread T;
      act : thread T;
      g : abstract Guardian;
    connections
      c1 : port mon.o -> act.i;
    flows
      react : end to end flow mon.f -> c1 -> act.f{flow_props};
    properties
{terms}
  end P.impl;
end Hs;
"#
    )
}

const ALL_TERMS: &str = "      Spar_Handshake::Check_Period => 10 ms applies to g;
      Spar_Handshake::Monitor_Latency => 5 ms applies to g;
      Spar_Handshake::Decision_Time => 20 ms applies to g;
      Spar_Handshake::Comms_Time => 4 ms applies to g;
      Spar_Handshake::Actuation_Time => 6 ms applies to g;
      Spar_Handshake::Recovery_Time => 30 ms applies to g;
      Spar_Handshake::Margin => 25 ms applies to g;";

fn tmp(name: &str, src: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("spar-handshake-{}-{name}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("hs.aadl");
    fs::write(&path, src).unwrap();
    path
}

/// The handshake_timing lines `spar analyze` prints, and its exit code.
fn run(name: &str, src: &str) -> (Vec<String>, i32) {
    let file = tmp(name, src);
    let out = Command::new(env!("CARGO_BIN_EXE_spar"))
        .args(["analyze", "--root", "Hs::P.impl", file.to_str().unwrap()])
        .output()
        .expect("spar binary runs");
    let text =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    let lines = text
        .lines()
        .filter(|l| l.contains("handshake_timing"))
        .map(str::to_string)
        .collect();
    (lines, out.status.code().unwrap_or(-1))
}

fn one(lines: &[String]) -> &str {
    assert_eq!(
        lines.len(),
        1,
        "expected one handshake_timing line: {lines:#?}"
    );
    &lines[0]
}

// rivet: verifies REQ-HANDSHAKE-TIMING-001
#[test]
fn a_component_obligation_within_its_bound_is_reported_with_its_slack() {
    // 10+5+20+4+6+30+25 = 100 ms against 100 ms: exactly on the bound meets it.
    let terms =
        format!("{ALL_TERMS}\n      Spar_Handshake::Time_To_Irrecoverable => 100 ms applies to g;");
    let (lines, code) = run("fits", &model(&terms, ""));
    let l = one(&lines);
    assert!(
        l.contains("fits Time_To_Irrecoverable 100.000 ms with 0.000 ms to spare"),
        "{l}"
    );
    assert!(
        l.contains("Margin 25.000") && l.contains("Recovery_Time 30.000"),
        "{l}"
    );
    assert_eq!(code, 0, "{lines:#?}");
}

// rivet: verifies REQ-HANDSHAKE-TIMING-001
#[test]
fn a_component_obligation_over_its_bound_is_an_error() {
    let terms =
        format!("{ALL_TERMS}\n      Spar_Handshake::Time_To_Irrecoverable => 99 ms applies to g;");
    let (lines, code) = run("over", &model(&terms, ""));
    let l = one(&lines);
    assert!(
        l.contains("100.000 ms exceeds Time_To_Irrecoverable 99.000 ms by 1.000 ms"),
        "{l}"
    );
    assert!(l.to_lowercase().contains("error"), "{l}");
    assert_ne!(code, 0);
}

// rivet: verifies REQ-HANDSHAKE-TIMING-001
#[test]
fn an_absent_term_is_not_zero() {
    // Without Recovery_Time the remaining six sum to 70 ms, under the bound;
    // the check must still refuse to pass it.
    let terms = ALL_TERMS
        .lines()
        .filter(|l| !l.contains("Recovery_Time"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n      Spar_Handshake::Time_To_Irrecoverable => 100 ms applies to g;";
    let (lines, code) = run("missing", &model(&terms, ""));
    let l = one(&lines);
    assert!(
        l.contains("not checked, Spar_Handshake::Recovery_Time not declared"),
        "{l}"
    );
    assert_ne!(code, 0);
}

// rivet: verifies REQ-HANDSHAKE-TIMING-001
#[test]
fn terms_without_a_bound_hold_no_obligation() {
    let (lines, code) = run("nobound", &model(ALL_TERMS, ""));
    let l = one(&lines);
    assert!(
        l.contains("no Time_To_Irrecoverable, so it holds no obligation"),
        "{l}"
    );
    assert!(l.to_lowercase().contains("warning"), "{l}");
    assert_eq!(code, 0, "{lines:#?}");
}

// rivet: verifies REQ-HANDSHAKE-TIMING-001
#[test]
fn a_flow_obligation_uses_the_flows_worst_case() {
    // Worst case 14 ms + Recovery 30 + Margin 6 = 50 ms.
    let fits = " { Spar_Handshake::Recovery_Time => 30 ms; Spar_Handshake::Margin => 6 ms; \
                Spar_Handshake::Time_To_Irrecoverable => 50 ms; }";
    let (lines, code) = run("flowfits", &model("", fits));
    let l = one(&lines);
    assert!(
        l.contains("flow worst case 14.000 + Recovery_Time 30.000 + Margin 6.000"),
        "{l}"
    );
    assert!(
        l.contains("fits Time_To_Irrecoverable 50.000 ms with 0.000 ms to spare"),
        "{l}"
    );
    assert_eq!(code, 0, "{lines:#?}");

    let over = fits.replace("50 ms", "49 ms");
    let (lines, code) = run("flowover", &model("", &over));
    let l = one(&lines);
    assert!(
        l.contains("exceeds Time_To_Irrecoverable 49.000 ms by 1.000 ms"),
        "{l}"
    );
    assert_ne!(code, 0);
}

// rivet: verifies REQ-HANDSHAKE-TIMING-001
#[test]
fn a_flow_obligation_refuses_chain_terms_counted_twice() {
    let doubled = " { Spar_Handshake::Check_Period => 1 ms; Spar_Handshake::Recovery_Time => 1 ms; \
                   Spar_Handshake::Margin => 1 ms; Spar_Handshake::Time_To_Irrecoverable => 1 sec; }";
    let (lines, code) = run("doubled", &model("", doubled));
    let l = one(&lines);
    assert!(
        l.contains("Spar_Handshake::Check_Period declared on the flow"),
        "{l}"
    );
    assert_ne!(code, 0);
}

// rivet: verifies REQ-HANDSHAKE-TIMING-001
#[test]
fn a_flow_obligation_without_its_margin_is_not_checked() {
    let nomargin = " { Spar_Handshake::Recovery_Time => 1 ms; \
                    Spar_Handshake::Time_To_Irrecoverable => 1 sec; }";
    let (lines, code) = run("nomargin", &model("", nomargin));
    let l = one(&lines);
    assert!(
        l.contains("not checked, Spar_Handshake::Margin not declared"),
        "{l}"
    );
    assert_ne!(code, 0);
}

// rivet: verifies REQ-HANDSHAKE-TIMING-001
#[test]
fn a_flow_with_untimed_elements_is_not_passed() {
    // Strip the actuator's timing: the worst case becomes a lower bound.
    let src = model(
        "",
        " { Spar_Handshake::Recovery_Time => 1 ms; Spar_Handshake::Margin => 1 ms; \
          Spar_Handshake::Time_To_Irrecoverable => 1 sec; }",
    )
    .replace("      act : thread T;", "      act : thread U;")
    .replace(
        "  abstract Guardian",
        "  thread U\n    features\n      i : in data port;\n      o : out data port;\n    flows\n      f : flow path i -> o;\n  end U;\n  abstract Guardian",
    );
    let (lines, _) = run("incomplete", &src);
    let l = one(&lines);
    assert!(
        l.contains("not checked, some elements on the flow carry no timing"),
        "{l}"
    );
    assert!(l.to_lowercase().contains("warning"), "{l}");
}

// rivet: verifies REQ-HANDSHAKE-TIMING-001
#[test]
fn an_unreadable_bound_is_an_error_not_an_absent_one() {
    // `s` is not an AADL time unit (`sec` is). Read as absent, the bound would
    // turn this obligation into "holds no obligation", a Warning that exits 0.
    let bad = " { Spar_Handshake::Recovery_Time => 1 ms; Spar_Handshake::Margin => 1 ms; \
               Spar_Handshake::Time_To_Irrecoverable => 1 s; }";
    let (lines, code) = run("unreadable", &model("", bad));
    let l = one(&lines);
    assert!(
        l.contains("not checked, Spar_Handshake::Time_To_Irrecoverable => '1 s' is not a time"),
        "{l}"
    );
    assert_ne!(code, 0);
}
