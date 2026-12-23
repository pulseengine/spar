//! ARINC-WINDOW-UTILIZATION counts each partition once per period of its own
//! (REQ-ARINC-WINDOW-PERIOD-001). 4 ms every
//! 5 ms, twice, is 160 % of a 10 ms frame.

use crate::{Analysis, Severity, arinc653::Arinc653Analysis};
use spar_hir_def::{Name, file_item_tree, instance::SystemInstance, resolver::GlobalScope};

/// The verdict on a processor with a 10 ms major frame and one partition per
/// `(execution time, period)`; an empty period is not stated.
fn window(partitions: &[(&str, &str)]) -> (Severity, String) {
    let mut subcomponents = String::new();
    for (i, (time, period)) in partitions.iter().enumerate() {
        let period = match *period {
            "" => String::new(),
            p => format!("Period => {p};"),
        };
        subcomponents += &format!(
            "p{i} : virtual processor Part {{ {period} Compute_Execution_Time => {time} .. {time}; }};\n"
        );
    }
    let src = format!(
        "package P
public
  virtual processor Part
  end Part;
  processor Cpu
  end Cpu;
  processor implementation Cpu.i
    subcomponents
      {subcomponents}
    properties
      Timing_Properties::Period => 10 ms;
  end Cpu.i;
  system S
  end S;
  system implementation S.i
    subcomponents
      cpu : processor Cpu.i;
  end S.i;
end P;
"
    );
    let db = spar_hir_def::HirDefDatabase::default();
    let file = spar_base_db::SourceFile::new(&db, "window.aadl".to_string(), src);
    let scope = GlobalScope::from_trees(vec![file_item_tree(&db, file)]);
    let inst =
        SystemInstance::instantiate(&scope, &Name::new("P"), &Name::new("S"), &Name::new("i"));
    assert!(inst.diagnostics.is_empty(), "{:?}", inst.diagnostics);
    let mut found: Vec<_> = Arinc653Analysis
        .analyze(&inst)
        .into_iter()
        .filter(|d| d.message.contains("partition window"))
        .collect();
    assert_eq!(found.len(), 1, "{found:#?}");
    let found = found.remove(0);
    (found.severity, found.message)
}

fn expect(partitions: &[(&str, &str)], severity: Severity, percent: &str) {
    let (got, message) = window(partitions);
    assert_eq!(got, severity, "{partitions:?}: {message}");
    assert!(
        message.contains(&format!(" {percent}% ")),
        "{partitions:?} should be {percent}%: {message}"
    );
}

// rivet: verifies REQ-ARINC-WINDOW-PERIOD-001
#[test]
fn a_period_shorter_than_the_frame_counts_more_than_once() {
    expect(
        &[("4 ms", "5 ms"), ("4 ms", "5 ms")],
        Severity::Error,
        "160.0",
    );
    expect(
        &[("2 ms", "5 ms"), ("3 ms", "5 ms")],
        Severity::Info,
        "100.0",
    );
}

// rivet: verifies REQ-ARINC-WINDOW-PERIOD-001
#[test]
fn a_period_equal_to_the_frame_counts_as_before() {
    expect(
        &[("4 ms", "10 ms"), ("4 ms", "10 ms")],
        Severity::Info,
        "80.0",
    );
    expect(
        &[("6 ms", "10 ms"), ("5 ms", "10 ms")],
        Severity::Error,
        "110.0",
    );
}

// rivet: verifies REQ-ARINC-WINDOW-PERIOD-001
#[test]
fn a_period_longer_than_the_frame_counts_less_than_once() {
    // Once per frame would be 120 %.
    expect(
        &[("8 ms", "20 ms"), ("4 ms", "10 ms")],
        Severity::Info,
        "80.0",
    );
}

// rivet: verifies REQ-ARINC-WINDOW-PERIOD-001
#[test]
fn a_period_that_does_not_divide_the_frame_is_exact() {
    // 1/3 + 2/3 is exactly all of the time, 1/3 + 2/3 + 1 ps / 10 ms is not.
    expect(
        &[("1 ms", "3 ms"), ("2 ms", "3 ms")],
        Severity::Info,
        "100.0",
    );
    expect(
        &[("1 ms", "3 ms"), ("2 ms", "3 ms"), ("1 ps", "10 ms")],
        Severity::Error,
        "100.1",
    );
    // 2/3 + 3/7 is 109.52 %, rounded up.
    expect(
        &[("2 ms", "3 ms"), ("3 ms", "7 ms")],
        Severity::Error,
        "109.6",
    );
    // 3/7 is 42.857 %, rounded to the nearest.
    expect(&[("3 ms", "7 ms")], Severity::Info, "42.9");
}

// rivet: verifies REQ-ARINC-WINDOW-PERIOD-001
#[test]
fn a_long_period_that_all_partitions_share_stays_exact() {
    // The third power of the period does not fit u128, so the common
    // denominator has to be the least one.
    let period = "9999999999999961 ps";
    let times = [
        "3000000000000000 ps",
        "3000000000000000 ps",
        "3999999999999961 ps",
    ];
    let needs: Vec<_> = times.iter().map(|&t| (t, period)).collect();
    expect(&needs, Severity::Info, "100.0");
}

// rivet: verifies REQ-ARINC-WINDOW-PERIOD-001
#[test]
fn a_partition_without_a_period_counts_once_per_frame() {
    expect(&[("4 ms", ""), ("4 ms", "")], Severity::Info, "80.0");
    expect(&[("4 ms", ""), ("4 ms", "5 ms")], Severity::Error, "120.0");
    expect(
        &[("4 ms", "0 ms"), ("4 ms", "5 ms")],
        Severity::Error,
        "120.0",
    );
}

// rivet: verifies REQ-ARINC-WINDOW-PERIOD-001
#[test]
fn slightly_too_much_is_never_ok() {
    // 100.01 %: the text must not say 100.0 % either.
    expect(
        &[("5001 us", "10 ms"), ("5 ms", "10 ms")],
        Severity::Error,
        "100.1",
    );
    // Three periods with no common factor: their product does not fit u128.
    let periods = [
        "9999999999999961 ps",
        "9999999999999937 ps",
        "9999999999999887 ps",
    ];
    let third = "3333333333333400 ps";
    let needs: Vec<_> = periods.iter().map(|&p| (third, p)).collect();
    expect(&needs, Severity::Error, "100.1");
    let needs: Vec<_> = periods
        .iter()
        .map(|&p| ("3000000000000000 ps", p))
        .collect();
    expect(&needs, Severity::Info, "90.0");
}
