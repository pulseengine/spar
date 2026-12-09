//! REQ-RTA-DEADLINE-LE-PERIOD-001 (#732): `rta` refuses a thread whose
//! Deadline exceeds its Period instead of reporting a response time.
//!
//! The recurrence spar runs examines the first job of the level-i busy
//! period only. That is exact while R <= T, and R <= D <= T guarantees it.
//! With D > T the busy period can hold a later job of the same thread that
//! misses while the first job meets its deadline (Lehoczky 1990).
//!
//! The model is the #732 reproduction. hi: Priority 10, T = 8 ms, C = 3 ms,
//! D = 8 ms. lo: Priority 1, T = 5 ms, C = 3 ms, D = 6 ms. Schedule from the
//! synchronous release at 0: hi runs [0,3), lo job 1 [3,6) (R = 6 <= 6),
//! lo job 2 (released 5) [6,8), hi job 2 [8,11), lo job 2 [11,12). lo job 2
//! finishes at 12 > 5 + 6 = 11: a miss. spar 0.49.0 printed
//! "response time 6.00 ms <= deadline 6.00 ms" for lo and exited 0.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

/// Two periodic threads on one processor; each is
/// `(name, priority, period, wcet, deadline)`.
fn model(pkg: &str, threads: &[(&str, u32, &str, &str, &str)]) -> String {
    let mut types = String::new();
    let mut subs = String::new();
    let mut binds = String::new();
    for (name, prio, period, wcet, deadline) in threads {
        types.push_str(&format!(
            "  thread T_{name}\n    properties\n      Dispatch_Protocol => Periodic;\n      \
             Period => {period};\n      Compute_Execution_Time => {wcet} .. {wcet};\n      \
             Deadline => {deadline};\n      Priority => {prio};\n  end T_{name};\n"
        ));
        subs.push_str(&format!("      {name} : thread T_{name};\n"));
        binds.push_str(&format!(
            "      Actual_Processor_Binding => (reference (cpu)) applies to app.{name};\n"
        ));
    }
    format!(
        "package {pkg}\npublic\n  processor Cpu\n  end Cpu;\n{types}  process P\n  end P;\n  \
         process implementation P.impl\n    subcomponents\n{subs}  end P.impl;\n  \
         system Top\n  end Top;\n  system implementation Top.impl\n    subcomponents\n      \
         cpu : processor Cpu;\n      app : process P.impl;\n    properties\n{binds}  \
         end Top.impl;\nend {pkg};\n"
    )
}

/// Run `spar analyze`; return (exit code, the `rta` lines naming a thread).
fn analyze(pkg: &str, src: &str) -> (Option<i32>, Vec<String>) {
    let dir = std::env::temp_dir().join(format!("spar-rta-dlp-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let file: PathBuf = dir.join(format!("{pkg}.aadl"));
    fs::write(&file, src).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_spar"))
        .args([
            "analyze",
            "--root",
            &format!("{pkg}::Top.impl"),
            file.to_str().unwrap(),
        ])
        .output()
        .expect("spar binary runs");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    let lines = stdout
        .lines()
        .chain(stderr.lines())
        .filter(|l| l.contains("rta") && l.contains("thread '"))
        .map(str::to_string)
        .collect();
    (out.status.code(), lines)
}

// rivet: verifies REQ-RTA-DEADLINE-LE-PERIOD-001
#[test]
fn deadline_greater_than_period_exits_1_naming_the_thread() {
    let src = model(
        "DlpRefuse",
        &[
            ("hi", 10, "8 ms", "3 ms", "8 ms"),
            ("lo", 1, "5 ms", "3 ms", "6 ms"),
        ],
    );
    let (code, lines) = analyze("DlpRefuse", &src);
    assert_eq!(code, Some(1), "an Error must fail the run: {lines:#?}");
    let lo: Vec<_> = lines.iter().filter(|l| l.contains("thread 'lo'")).collect();
    assert_eq!(lo.len(), 1, "{lines:#?}");
    assert!(
        lo[0].contains("Deadline 6.00 ms > Period 5.00 ms"),
        "{lines:#?}"
    );
    assert!(!lo[0].contains("response time 6.00 ms"), "{lines:#?}");
    // Non-vacuity: the pass ran and still analysed hi (D = T).
    assert!(
        lines
            .iter()
            .any(|l| l.contains("thread 'hi'") && l.contains("response time 3.00 ms")),
        "{lines:#?}"
    );
}

// rivet: verifies REQ-RTA-DEADLINE-LE-PERIOD-001
#[test]
fn deadline_equal_to_period_is_still_analysed() {
    // Control: the same model with lo's Deadline = Period = 5 ms. Now
    // R_lo = 3 + ceil(R/8)·3 = 6 > 5, an ordinary deadline miss, which the
    // single-job recurrence reports exactly.
    let src = model(
        "DlpControl",
        &[
            ("hi", 10, "8 ms", "3 ms", "8 ms"),
            ("lo", 1, "5 ms", "3 ms", "5 ms"),
        ],
    );
    let (code, lines) = analyze("DlpControl", &src);
    assert_eq!(code, Some(1), "{lines:#?}");
    assert!(!lines.iter().any(|l| l.contains("> Period")), "{lines:#?}");
    assert!(
        lines
            .iter()
            .any(|l| l.contains("thread 'lo'") && l.contains("misses deadline")),
        "{lines:#?}"
    );
}
