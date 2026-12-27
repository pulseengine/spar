//! What spar does not build is missing from every analysis, so it is built or
//! it is an error. REQ-HIR-NO-LOST-PARTS-001.

use std::fs;
use std::process::Command;

/// A process with one thread that needs `ms` in every 10 ms.
fn process(ms: u32) -> String {
    format!(
        "  thread T
    properties
      Dispatch_Protocol => Periodic;
      Period => 10 ms;
      Deadline => 10 ms;
      Compute_Execution_Time => {ms} ms .. {ms} ms;
  end T;
  process P
  end P;
  process implementation P.i
    subcomponents
      t : thread T;
  end P.i;
"
    )
}

/// `S.i` with the process `a` and the subcomponent `n` on one processor.
fn system(n: &str) -> String {
    format!(
        "  processor Cpu
  end Cpu;
  system S
  end S;
  system implementation S.i
    subcomponents
      cpu : processor Cpu;
      a : process P.i;
      n : {n};
    properties
      Actual_Processor_Binding => (reference (cpu)) applies to a;
      Actual_Processor_Binding => (reference (cpu)) applies to n;
  end S.i;
"
    )
}

/// Whether `spar analyze` passes the model, and what it prints.
fn analyze(name: &str, src: &str) -> (bool, String) {
    let dir = std::env::temp_dir().join(format!("spar-parts-{}-{name}", std::process::id()));
    // Two tests with one name would read each other's model.
    fs::create_dir(&dir).unwrap();
    let file = dir.join("o.aadl");
    fs::write(&file, src).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_spar"))
        .args(["analyze", "--root", "O::S.i"])
        .arg(&file)
        .output()
        .expect("spar runs");
    fs::remove_dir_all(&dir).unwrap();
    let text = String::from_utf8([out.stdout, out.stderr].concat()).unwrap();
    (out.status.success(), text)
}

/// A process holds an array of threads of 3 ms, next to one thread of 3 ms.
fn array(size: &str) -> (bool, String) {
    let threads = format!(
        "  process Q
  end Q;
  process implementation Q.i
    subcomponents
      t : thread T {size};
  end Q.i;
"
    );
    let set = "property set PS is
  Two : constant aadlinteger => 2;
  Also_Two : constant aadlinteger => PS::Two;
  Tick : constant aadlinteger => 0;
end PS;
";
    let name: String = size.chars().filter(char::is_ascii_alphanumeric).collect();
    analyze(
        &format!("array{name}"),
        &format!(
            "package O\npublic\n  with PS;\n{}{threads}{}end O;\n{set}",
            process(3),
            system("process Q.i")
        ),
    )
}

// rivet: verifies REQ-HIR-NO-LOST-PARTS-001
#[test]
fn an_array_sized_by_a_constant_has_all_its_elements() {
    for size in ["[2]", "[PS::Two]", "[ps::two]", "[PS::Also_Two]", "[0_2]"] {
        let (ok, text) = array(size);
        assert!(ok && text.contains("utilization: 90.0%"), "{size}: {text}");
    }
    let (ok, text) = array("[1_0]");
    assert!(!ok && text.contains("utilization 330.0%"), "{text}");
}

// rivet: verifies REQ-HIR-NO-LOST-PARTS-001
#[test]
fn an_array_that_is_not_built_is_an_error() {
    for size in ["[PS::Three]", "[Two]", "[Missing::Two]"] {
        let (ok, text) = array(size);
        assert!(
            !ok && text.contains("is no number and no constant"),
            "{size}: {text}"
        );
    }
    let (ok, text) = array("[1][2]");
    assert!(!ok && text.contains("an array of 2 dimensions"), "{text}");
    let (ok, text) = array("[PS::Tick]");
    assert!(!ok && text.contains("is zero"), "{text}");
}

// rivet: verifies REQ-HIR-NO-LOST-PARTS-001
#[test]
fn a_part_of_an_unknown_type_is_an_error() {
    let frame = |x: &str| {
        format!(
            "  system F
    prototypes
      w : process;
  end F;
  system implementation F.i
    subcomponents
      x : process {x};
  end F.i;
"
        )
    };
    let model = |x: &str, n: &str| {
        let parts = [process(6), frame(x), system(n)].concat();
        format!("package O\npublic\n{parts}end O;\n")
    };
    let (ok, text) = analyze("proto", &model("w", "system F.i (w => process P.i)"));
    assert!(
        !ok && text.contains("which is a prototype, so it was built without"),
        "{text}"
    );
    let (ok, text) = analyze("typo", &model("PP", "system F.i"));
    assert!(
        !ok && text.contains("no classifier of package 'O'"),
        "{text}"
    );
    // The part itself is there: 12 of 10 ms.
    let (ok, text) = analyze("direct", &model("P.i", "system F.i"));
    assert!(!ok && text.contains("utilization 120.0%"), "{text}");
}

/// The type of a package that is not loaded is unknown, which is no error.
// rivet: verifies REQ-HIR-NO-LOST-PARTS-001
#[test]
fn a_type_of_a_package_that_is_not_loaded_is_no_error() {
    let src = format!(
        "package O\npublic\n  with Other;\n{}{}end O;\n",
        process(3),
        system("process Other::Q")
    );
    let (_, text) = analyze("other", &src);
    assert!(!text.contains("built empty"), "{text}");
}

/// `Lib::F.i` holds a `P.i` of `Lib`. `O` has a `P.i` of its own.
// rivet: verifies REQ-HIR-NO-LOST-PARTS-001
#[test]
fn an_inherited_part_keeps_the_type_of_its_package() {
    let lib = format!(
        "package Lib\npublic\n{}  system F
  end F;
  system implementation F.i
    subcomponents
      x : process P.i;
  end F.i;
end Lib;
",
        process(8)
    );
    let own = "  system G extends Lib::F
  end G;
  system implementation G.i extends Lib::F.i
  end G.i;
";
    for (name, own, n) in [
        ("inherited", own, "system G.i"),
        ("lib-direct", "", "system Lib::F.i"),
    ] {
        let src = format!(
            "{lib}package O\npublic\n  with Lib;\n{}{own}{}end O;\n",
            process(1),
            system(n)
        );
        let (ok, text) = analyze(name, &src);
        assert!(ok && text.contains("utilization: 90.0%"), "{name}: {text}");
    }
}

/// `Lib::Sw` and `Lib::Hw` are two packages, and `Lib::Sw::P.i` is a process
/// of the first: 6 ms here and 6 ms there are 12 of 10 ms.
// rivet: verifies REQ-HIR-NO-LOST-PARTS-001
#[test]
fn a_package_name_counts_with_all_its_parts() {
    let hw = "package Lib::Hw\npublic\n  processor Big\n  end Big;\nend Lib::Hw;\n";
    for (name, sw, clause, n) in [
        ("one", "Lib", "with Lib;", "process Lib::P.i"),
        (
            "two",
            "Lib::Sw",
            "with Lib::Sw, Lib::Hw;",
            "process Lib::Sw::P.i",
        ),
        (
            "three",
            "Lib::Sw::App",
            "with Lib::Sw::App;",
            "process Lib::Sw::App::P.i",
        ),
        ("case", "Lib::Sw", "with lib::sw;", "process LIB::SW::p.I"),
        (
            "spaces",
            "Lib::Sw",
            "with Lib :: Sw;",
            "process Lib :: Sw :: P.i",
        ),
        (
            "package-alias",
            "Lib::Sw",
            "with Lib::Sw;\n  L renames package Lib::Sw;",
            "process L::P.i",
        ),
        (
            "type-alias",
            "Lib::Sw",
            "with Lib::Sw;\n  Q renames process Lib::Sw::P;",
            "process Q.i",
        ),
    ] {
        let lib = format!("package {sw}\npublic\n{}end {sw};\n", process(6));
        let own = [process(6), system(n)].concat();
        for libs in [[lib.as_str(), hw], [hw, lib.as_str()]] {
            let src = format!(
                "{}package O\npublic\n  {clause}\n{own}end O;\n",
                libs.concat()
            );
            let (ok, text) = analyze(name, &src);
            assert!(!ok && text.contains("utilization 120.0%"), "{name}: {text}");
        }
    }
}

// rivet: verifies REQ-HIR-NO-LOST-PARTS-001
#[test]
fn the_root_may_be_in_a_package_whose_name_has_parts() {
    let dir = std::env::temp_dir().join(format!("spar-parts-{}-root", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("o.aadl");
    let body = [process(6), system("process P.i")].concat();
    fs::write(
        &file,
        format!("package Top::Sys\npublic\n{body}end Top::Sys;\n"),
    )
    .unwrap();
    for (root, built) in [("Top::Sys::S.i", true), ("Top::S.i", false)] {
        let out = Command::new(env!("CARGO_BIN_EXE_spar"))
            .args(["analyze", "--root", root])
            .arg(&file)
            .output()
            .expect("spar runs");
        let text = String::from_utf8([out.stdout, out.stderr].concat()).unwrap();
        assert_eq!(text.contains("utilization 120.0%"), built, "{root}: {text}");
        let full = "write the whole package name: Top::Sys::S.i";
        assert_eq!(text.contains(full), !built, "{root}: {text}");
        assert!(!out.status.success(), "{root}: {text}");
    }
    fs::remove_dir_all(&dir).unwrap();
}
