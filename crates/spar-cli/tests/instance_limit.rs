//! A model over the instance limit is refused by every command that
//! instantiates one, and never analyzed in part (REQ-INSTANCE-LIMIT-001).

use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

const MODEL: &str = "\
package P
public
  device D
  end D;
  system Top
  end Top;
  system implementation Top.i
    subcomponents
      d : device D [9];
  end Top.i;
end P;
";

fn spar(args: &[&str]) -> Output {
    let dir = env!("CARGO_TARGET_TMPDIR");
    // The tests run in parallel, so each call has a file of its own.
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    let call = CALLS.fetch_add(1, Ordering::Relaxed);
    let file = format!("{dir}/instance_limit_{call}.aadl");
    std::fs::write(&file, MODEL).expect("model is written");
    Command::new(env!("CARGO_BIN_EXE_spar"))
        .args(args)
        .arg(file)
        .output()
        .expect("spar runs")
}

// rivet: verifies REQ-INSTANCE-LIMIT-001
#[test]
fn over_the_limit_is_an_error_with_no_output() {
    for command in [
        &["instance"][..],
        &["instance", "--format", "json"],
        &["analyze"],
        &["analyze", "--format", "json"],
        &["modes"],
    ] {
        let args = [command, &["--root", "P::Top.i", "--max-instances", "9"]].concat();
        let out = spar(&args);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{command:?}: {stderr}");
        assert!(
            stderr.contains("more than 9 instances"),
            "{command:?}: {stderr}"
        );
        assert!(
            stderr.contains("--max-instances <n>"),
            "{command:?}: {stderr}"
        );
        assert!(out.stdout.is_empty(), "{command:?} printed a partial model");
    }
}

// rivet: verifies REQ-INSTANCE-LIMIT-001
#[test]
fn the_flag_raises_the_limit() {
    let out = spar(&["--max-instances", "10", "instance", "--root", "P::Top.i"]);
    assert_eq!(out.status.code(), Some(0));
    let out = spar(&["instance", "--root", "P::Top.i"]);
    assert_eq!(out.status.code(), Some(0), "the default is far higher");
}

// rivet: verifies REQ-INSTANCE-LIMIT-001
#[test]
fn a_bad_value_is_a_usage_error() {
    for value in ["0", "-1", "many"] {
        let out = spar(&["instance", "--max-instances", value]);
        assert_eq!(out.status.code(), Some(2), "{value}");
    }
}
