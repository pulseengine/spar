//! REQ-AADL-PROPERTY-DUPLICATE-001 (#684): two non-append associations of the
//! same property on one element are a PROP-DUPLICATE warning.
//!
//! On v0.49.0 the check read the instance PropertyMap, where a later
//! non-append association has already replaced the earlier one, so it could
//! never fire. These tests run `spar analyze` end to end.
//!
//! NON-VACUITY: `two_plain_periods_warn_once` is red on origin/main 7703cbd
//! (no PROP-DUPLICATE line). The controls (a single Period, an append pair,
//! associations in different modes or applied to different targets) must
//! give none, so a check that warned on every property fails.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A thread type carrying `thread_props`, inside a system implementation
/// carrying `system_props`, with two process subcomponents `p` and `q` and
/// two modes `m1`/`m2` on the system.
fn model(thread_props: &str, system_props: &str) -> String {
    format!(
        r#"
package Dup
public
  thread T
    properties
      Dispatch_Protocol => Periodic;
{thread_props}
  end T;
  thread implementation T.i
  end T.i;
  process P
  end P;
  process implementation P.i
    subcomponents
      t : thread T.i;
  end P.i;
  system S
  end S;
  system implementation S.i
    subcomponents
      p : process P.i;
      q : process P.i;
    modes
      m1 : initial mode;
      m2 : mode;
    properties
{system_props}
  end S.i;
end Dup;
"#
    )
}

fn tmp(src: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("spar-dup-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{}.aadl", NEXT.fetch_add(1, Ordering::Relaxed)));
    fs::write(&path, src).unwrap();
    path
}

/// The PROP-DUPLICATE lines of `spar analyze --format json`'s diagnostics.
fn dup_messages(thread_props: &str, system_props: &str) -> Vec<String> {
    let file = tmp(&model(thread_props, system_props));
    let out = Command::new(env!("CARGO_BIN_EXE_spar"))
        .args(["analyze", "--format", "json", "--root", "Dup::S.i"])
        .arg(&file)
        .output()
        .expect("spar binary runs");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "analyze json: {e}\n{}",
            String::from_utf8_lossy(&out.stdout)
        )
    });
    v["diagnostics"]
        .as_array()
        .expect("diagnostics array")
        .iter()
        .filter_map(|d| d["message"].as_str())
        .filter(|m| m.starts_with("PROP-DUPLICATE"))
        .map(str::to_string)
        .collect()
}

// rivet: verifies REQ-AADL-PROPERTY-DUPLICATE-001
#[test]
fn two_plain_periods_warn_once() {
    let d = dup_messages("      Period => 10 ms;\n      Period => 20 ms;", "");
    assert_eq!(d.len(), 1, "{d:?}");
    assert!(d[0].contains("property 'Period'"), "{d:?}");
    assert!(d[0].contains("on 'T'"), "{d:?}");
}

// rivet: verifies REQ-AADL-PROPERTY-DUPLICATE-001
#[test]
fn three_plain_periods_still_warn_once() {
    let d = dup_messages(
        "      Period => 10 ms;\n      Period => 20 ms;\n      Period => 30 ms;",
        "",
    );
    assert_eq!(d.len(), 1, "{d:?}");
}

// rivet: verifies REQ-AADL-PROPERTY-DUPLICATE-001
#[test]
fn names_compare_case_insensitively() {
    let d = dup_messages("      Period => 10 ms;\n      PERIOD => 20 ms;", "");
    assert_eq!(d.len(), 1, "{d:?}");
}

// rivet: verifies REQ-AADL-PROPERTY-DUPLICATE-001
#[test]
fn single_period_gives_none() {
    assert!(dup_messages("      Period => 10 ms;", "").is_empty());
}

// rivet: verifies REQ-AADL-PROPERTY-DUPLICATE-001
#[test]
fn append_pair_gives_none() {
    let d = dup_messages(
        "      Source_Text +=> (\"a.c\");\n      Source_Text +=> (\"b.c\");",
        "",
    );
    assert!(d.is_empty(), "{d:?}");
}

// rivet: verifies REQ-AADL-PROPERTY-DUPLICATE-001
#[test]
fn different_applies_to_targets_give_none() {
    let d = dup_messages(
        "",
        "      Period => 10 ms applies to p.t;\n      Period => 20 ms applies to q.t;",
    );
    assert!(d.is_empty(), "{d:?}");
}

// rivet: verifies REQ-AADL-PROPERTY-DUPLICATE-001
#[test]
fn same_applies_to_target_warns_and_names_it() {
    let d = dup_messages(
        "",
        "      Period => 10 ms applies to p.t;\n      Period => 20 ms applies to p.t;",
    );
    assert_eq!(d.len(), 1, "{d:?}");
    assert!(d[0].contains("applied to 'p.t'"), "{d:?}");
    assert!(d[0].contains("on 'S.i'"), "{d:?}");
}

// rivet: verifies REQ-AADL-PROPERTY-DUPLICATE-001
#[test]
fn different_modes_give_none() {
    let d = dup_messages(
        "",
        "      Period => 10 ms in modes (m1) applies to p.t;\n      Period => 20 ms in modes (m2) applies to p.t;",
    );
    assert!(d.is_empty(), "{d:?}");
}
