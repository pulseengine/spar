//! A partition is no whole processor. `rta` does not read when a partition
//! gets the processor, so it does not say that a thread in one is in time.
//! REQ-RTA-PARTITION-NOT-CHECKED-001.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

/// Two processes with one thread each, of `a` and `b` ms in every 10 ms, bound
/// to `on_a` and `on_b`: the partitions `cpu.v1` and `cpu.v2`, or `cpu`.
fn model(a: u32, b: u32, on_a: &str, on_b: &str) -> String {
    let process = |name: &str, ms: u32| {
        format!(
            "  thread T{name}
    properties
      Dispatch_Protocol => Periodic;
      Period => 10 ms;
      Deadline => 10 ms;
      Compute_Execution_Time => {ms} ms .. {ms} ms;
  end T{name};
  process P{name}
  end P{name};
  process implementation P{name}.i
    subcomponents
      t : thread T{name};
  end P{name}.i;
"
        )
    };
    format!(
        "package O
public
{}{}  virtual processor Part
  end Part;
  processor Cpu
  end Cpu;
  processor implementation Cpu.i
    subcomponents
      v1 : virtual processor Part;
      v2 : virtual processor Part;
  end Cpu.i;
  system S
  end S;
  system implementation S.i
    subcomponents
      cpu : processor Cpu.i;
      p1 : process PA.i;
      p2 : process PB.i;
    properties
      Actual_Processor_Binding => (reference ({on_a})) applies to p1;
      Actual_Processor_Binding => (reference ({on_b})) applies to p2;
  end S.i;
end O;
",
        process("A", a),
        process("B", b)
    )
}

/// Runs `spar <command> --root O::S.i [requirements] <model>`.
fn spar(name: &str, command: &str, requirements: Option<&str>, src: &str) -> (bool, String) {
    let dir: PathBuf =
        std::env::temp_dir().join(format!("spar-part-{}-{name}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let mut run = Command::new(env!("CARGO_BIN_EXE_spar"));
    run.args(command.split(' ')).args(["--root", "O::S.i"]);
    if let Some(text) = requirements {
        fs::write(dir.join("r.toml"), text).unwrap();
        run.arg(dir.join("r.toml"));
    }
    fs::write(dir.join("o.aadl"), src).unwrap();
    let out = run.arg(dir.join("o.aadl")).output().expect("spar runs");
    fs::remove_dir_all(&dir).unwrap();
    let text = String::from_utf8([out.stdout, out.stderr].concat()).unwrap();
    (out.status.success(), text)
}

// rivet: verifies REQ-RTA-PARTITION-NOT-CHECKED-001
#[test]
fn a_thread_in_a_partition_is_not_called_in_time() {
    let (ok, text) = spar("in", "analyze", None, &model(8, 1, "cpu.v1", "cpu.v2"));
    assert!(ok, "{text}");
    assert_eq!(
        text.matches("was not checked: rta does not").count(),
        2,
        "{text}"
    );
    assert!(!text.contains("<= deadline"), "{text}");
    // Bound to the processor itself it is checked.
    let (ok, text) = spar("on", "analyze", None, &model(8, 1, "cpu", "cpu"));
    assert!(ok && !text.contains("not checked"), "{text}");
    assert_eq!(text.matches("<= deadline").count(), 2, "{text}");
}

// rivet: verifies REQ-RTA-PARTITION-NOT-CHECKED-001
#[test]
fn a_thread_that_misses_with_a_whole_processor_is_an_error_in_a_partition() {
    let (ok, text) = spar("miss", "analyze", None, &model(6, 6, "cpu.v1", "cpu.v1"));
    assert!(!ok && text.contains("misses deadline"), "{text}");
}

// rivet: verifies REQ-RTA-PARTITION-NOT-CHECKED-001
#[test]
fn all_partitions_share_their_processor() {
    let sum = "threads of all its partitions";
    let (ok, text) = spar("sum", "analyze", None, &model(8, 8, "cpu.v1", "cpu.v2"));
    assert!(
        !ok && text.contains("utilization 160.0% by the 2 threads of all"),
        "{text}"
    );
    // One thread in a partition, one beside it.
    let (ok, text) = spar("mixed", "analyze", None, &model(8, 3, "cpu.v1", "cpu"));
    assert!(
        !ok && text.contains("utilization 110.0% by the 2 threads of all"),
        "{text}"
    );
    // Exactly full is not too much.
    let (ok, text) = spar("full", "analyze", None, &model(9, 1, "cpu.v1", "cpu.v2"));
    assert!(ok && !text.contains(sum), "{text}");
}

// rivet: verifies REQ-RTA-PARTITION-NOT-CHECKED-001
#[test]
fn verify_does_not_pass_what_was_not_checked() {
    let requirement = "[[requirement]]
id = \"R\"
description = \"each thread is in time\"
analysis = \"rta\"
";
    let verify =
        |name: &str, on_a, on_b| spar(name, "verify", Some(requirement), &model(8, 1, on_a, on_b));
    let (ok, text) = verify("v-in", "cpu.v1", "cpu.v2");
    assert!(!ok && text.contains("NOT CHECKED"), "{text}");
    assert!(text.contains("0 passed, 1 failed"), "{text}");
    let (ok, text) = verify("v-on", "cpu", "cpu");
    assert!(ok && text.contains("1 passed, 0 failed"), "{text}");
}

/// An assertion about the findings of an analysis is a second way to ask.
// rivet: verifies REQ-RTA-PARTITION-NOT-CHECKED-001
#[test]
fn an_assertion_does_not_pass_on_what_was_not_checked() {
    let file = |analysis: &str| {
        format!(
            "[[assertion]]
id = \"A\"
description = \"no findings\"
check = \"analysis('{analysis}').diagnostics.none(severity == 'error')\"
"
        )
    };
    let ask = |name: &str, analysis: &str, on_a, on_b| {
        let src = model(8, 1, on_a, on_b);
        spar(name, "verify", Some(&file(analysis)), &src)
    };
    let (ok, text) = ask("a-in", "rta", "cpu.v1", "cpu.v2");
    assert!(!ok && text.contains("NOT CHECKED"), "{text}");
    assert!(text.contains("0 passed, 1 failed"), "{text}");
    for (name, analysis, on_a, on_b) in [
        ("a-on", "rta", "cpu", "cpu"),
        ("a-other", "scheduling", "cpu.v1", "cpu.v2"),
    ] {
        let (ok, text) = ask(name, analysis, on_a, on_b);
        assert!(ok && text.contains("1 passed, 0 failed"), "{name}: {text}");
    }
}

/// Threads of a mode are added up in that mode.
// rivet: verifies REQ-RTA-PARTITION-NOT-CHECKED-001
#[test]
fn all_partitions_share_their_processor_in_each_mode() {
    let modal = |a: u32, b: u32| {
        let src = model(a, b, "cpu.v1", "cpu.v2");
        ["A", "B"].iter().fold(src, |src, n| {
            src.replace(
                &format!("      t : thread T{n};\n"),
                &format!(
                    "      t : thread T{n} in modes (m);\n    modes\n      m : initial mode;\n      \
                     n : mode;\n"
                ),
            )
        })
    };
    let sum = "by the 2 threads of all its partitions";
    let (ok, text) = spar("som", "analyze --per-som", None, &modal(8, 8));
    assert!(
        !ok && text.contains(sum) && text.contains("[mode: "),
        "{text}"
    );
    let (ok, text) = spar("som-fits", "analyze --per-som", None, &modal(8, 2));
    assert!(ok && !text.contains(sum), "{text}");
}

/// The handler answers in 0.2 of its 1 ms. With 0.9 ms until the interrupt is
/// taken it is late, on a whole processor and so in a partition of it too.
// rivet: verifies REQ-RTA-PARTITION-NOT-CHECKED-001
#[test]
fn a_late_interrupt_chain_is_an_error_in_a_partition() {
    let fixture = include_str!("../../spar-analysis/tests/fixtures/rta/irq_brake_handler.aadl");
    let chain = |name: &str, latency: &str, on: &str| {
        let src = fixture
            .replace("BrakeIrq", "O")
            .replace("BrakeSys", "S")
            .replace("S.impl", "S.i")
            .replace("=> 10 us;", &format!("=> {latency};"))
            .replace("  processor implementation cpu.basic\n", "  virtual processor part\n  end part;\n  processor implementation cpu.basic\n    subcomponents\n      v : virtual processor part;\n")
            .replace("applies to wheel_sensor, proc.handler;", &format!("applies to wheel_sensor;\n      Deployment_Properties::Actual_Processor_Binding => (reference ({on})) applies to proc.handler;"));
        spar(name, "analyze", None, &src)
    };
    for (name, on) in [("irq-on", "cpu1"), ("irq-in", "cpu1.v")] {
        let (ok, text) = chain(name, "900 us", on);
        assert!(
            !ok && text.contains("misses deadline: predicted"),
            "{on}: {text}"
        );
    }
    let (ok, text) = chain("irq-early", "10 us", "cpu1.v");
    assert!(ok && text.contains("was not checked"), "{text}");
    assert!(
        !text.contains("IRQ chain via") && !text.contains("response band"),
        "{text}"
    );
}
