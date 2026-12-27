//! A name that does not lead to exactly one classifier is an error.
//! REQ-HIR-NAMES-RESOLVE-OR-FAIL-001.

use std::fs;
use std::process::Command;

/// Run `spar analyze` on the files, in this order; whether it passes, and what
/// it prints.
fn analyze(files: &[&str]) -> (bool, String) {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let next = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("spar-names-{}-{next}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mut spar = Command::new(env!("CARGO_BIN_EXE_spar"));
    spar.args(["analyze", "--root", "M::S.i"]);
    for (at, text) in files.iter().enumerate() {
        let file = dir.join(format!("{at}.aadl"));
        fs::write(&file, text).unwrap();
        spar.arg(file);
    }
    let out = spar.output().expect("spar runs");
    fs::remove_dir_all(&dir).unwrap();
    let text = String::from_utf8([out.stdout, out.stderr].concat()).unwrap();
    (out.status.success(), text)
}

const B: &str = "package B
public
  device Sensor
    properties
      SEI::GrossWeight => 9.0 kg;
  end Sensor;
  device Cam extends Sensor
  end Cam;
end B;
";

/// `S.i` with `first` and `second` below a limit of 10 kg; `more` is declared
/// before it.
fn system(with: &str, more: &str, first: &str, second: &str) -> String {
    format!(
        "package M
public
  with {with};
  {more}
  system S
  end S;
  system implementation S.i
    subcomponents
      a : {first};
      b : {second};
    properties
      SEI::WeightLimit => 10.0 kg;
  end S.i;
end M;
"
    )
}

#[track_caller]
fn weighs_18_kg(files: &[&str]) {
    let (passes, text) = analyze(files);
    assert!(!passes && text.contains("18.00 kg"), "{text}");
}

#[track_caller]
fn is_refused(files: &[&str], because: &str) {
    let (passes, text) = analyze(files);
    assert!(!passes && text.contains(because), "{because}: {text}");
}

// rivet: verifies REQ-HIR-NAMES-RESOLVE-OR-FAIL-001
#[test]
fn an_alias_is_the_classifier_it_stands_for() {
    let m = |second| {
        system(
            "B",
            "Heavy renames device B::Sensor;",
            "device B::Sensor",
            second,
        )
    };
    weighs_18_kg(&[B, &m("device B::Sensor")]);
    weighs_18_kg(&[B, &m("device Heavy")]);

    let b = B.replace(
        "end B;",
        "  device implementation Sensor.i\n  end Sensor.i;\nend B;",
    );
    weighs_18_kg(&[&b, &m("device Heavy.i")]);
}

// rivet: verifies REQ-HIR-NAMES-RESOLVE-OR-FAIL-001
#[test]
fn parents_of_one_name_in_two_packages_are_two() {
    // A::Lidar, A::Sensor, B::Cam, B::Sensor.
    let a = "package A
public
  with B;
  device Sensor extends B::Cam
  end Sensor;
  device Lidar extends Sensor
  end Lidar;
end A;
";
    weighs_18_kg(&[
        B,
        a,
        &system("A, B", "", "device B::Sensor", "device A::Lidar"),
    ]);
}

// rivet: verifies REQ-HIR-NAMES-RESOLVE-OR-FAIL-001
#[test]
fn a_name_that_leads_nowhere_is_an_error() {
    let more = "device X extends Gone
  end X;
  device Y extends Lost::Gone
  end Y;
  thread T
  end T;
  device Z
    features
      p : out data port Gone;
  end Z;
  device Q
    features
      p : out data port T;
  end Q;
  device G
    features
      g : feature group F;
  end G;
  feature group F extends Gone
  end F;
  device I
  end I;
  device implementation I.i extends I.gone
  end I.i;";
    let m = |second| system("B", more, "device B::Sensor", second);
    let missing = "is no classifier of package 'M'";
    is_refused(&[B, &m("device X")], missing);
    is_refused(
        &[B, &m("device Y")],
        "package 'Lost' is in none of the files given; give spar this file as well",
    );
    is_refused(&[B, &m("device Z")], missing);
    is_refused(&[B, &m("device Q")], "'T' is no data");
    is_refused(&[B, &m("device G")], "what 'M::F' extends is missing");
    is_refused(&[B, &m("device I.i")], "what 'M::I.i' extends is missing");
    is_refused(&[B, &m("device Gone")], missing);
    is_refused(&[B, &m("device Lost::Gone")], "in none of the files");
    is_refused(
        &[B, &m("process T")],
        "'b' is a process, but 'T' is a thread",
    );
}

// rivet: verifies REQ-HIR-NAMES-RESOLVE-OR-FAIL-001
#[test]
fn a_name_with_two_meanings_is_an_error() {
    let twice = "device X\n  end X;\n  device X\n  end X;";
    let m = system("B", twice, "device B::Sensor", "device X");
    is_refused(&[B, &m], "'X' is declared more than once in package 'M'");

    // The same package in two files.
    let m = system("B", "", "device B::Sensor", "device B::Sensor");
    is_refused(
        &[B, B, &m],
        "package 'B' of 'B::Sensor' is declared more than once",
    );

    // `Sensor` is in both packages, and neither is named.
    let a = B.replace("B;", "A;").replace("package B", "package A");
    let m = system("A, B", "", "device B::Sensor", "device Sensor");
    is_refused(
        &[&a, B, &m],
        "more than one of the packages named in `with`",
    );

    // A prototype hides the classifier of its name.
    let more = "process P
    prototypes
      T : thread;
  end P;
  thread T
  end T;
  process implementation P.i
    subcomponents
      t : thread T;
  end P.i;";
    let m = system("B", more, "device B::Sensor", "process P.i");
    is_refused(&[B, &m], "'T', which is a prototype");
}

// rivet: verifies REQ-HIR-NAMES-RESOLVE-OR-FAIL-001
#[test]
fn data_types_of_one_name_in_two_packages_are_two() {
    let l = "package L
public
  data D
  end D;
  device A
    features
      o : out data port D;
  end A;
end L;
";
    let m = |port: &str| {
        let more = format!(
            "DD renames data L::D;
  data D
  end D;
  device B
    features
      i : in data port {port};
  end B;"
        );
        let m = system("L", &more, "device L::A", "device B");
        m.replace(
            "    properties\n      SEI::WeightLimit => 10.0 kg;",
            "    connections\n      c : port a.o -> b.i;",
        )
    };
    is_refused(&[l, &m("D")], "has classifier 'L::D'");
    for same in ["L::D", "DD", "l::d"] {
        let (passes, text) = analyze(&[l, &m(same)]);
        assert!(passes, "{same}: {text}");
    }
}

// rivet: verifies REQ-HIR-NAMES-RESOLVE-OR-FAIL-001
#[test]
fn modes_and_flows_of_a_parent_are_inherited() {
    let more = "device Base
    features
      i : in data port;
      o : out data port;
      e : in event port;
    flows
      f : flow path i -> o;
    modes
      on : initial mode;
      off : mode;
      on -[ e ]-> off;
  end Base;
  device X extends Base
  end X;";
    let m = system("B", more, "device B::Sensor", "device X");
    let dir = std::env::temp_dir().join(format!("spar-names-modes-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let file = dir.join("m.aadl");
    fs::write(&file, m).unwrap();
    fs::write(dir.join("b.aadl"), B).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_spar"))
        .args(["modes", "--root", "M::S.i"])
        .args([&file, &dir.join("b.aadl")])
        .output()
        .expect("spar runs");
    fs::remove_dir_all(&dir).unwrap();
    let text = String::from_utf8([out.stdout, out.stderr].concat()).unwrap();
    assert!(text.contains("Modes: on, off"), "{text}");
}

// rivet: verifies REQ-HIR-NAMES-RESOLVE-OR-FAIL-001
#[test]
fn a_flow_of_a_parent_is_a_flow_of_the_child() {
    // `f` is declared in `Base` only, and no end-to-end flow uses it.
    let more = "device Src
    features
      o : out data port;
    flows
      s : flow source o;
  end Src;
  device Base
    features
      i : in data port;
    flows
      f : flow sink i;
  end Base;
  device X extends Base
  end X;";
    let m = system("B", more, "device Src", "device X").replace(
        "    properties\n      SEI::WeightLimit => 10.0 kg;",
        "    connections
      c : port a.o -> b.i;
    flows
      e : end to end flow a.s -> c -> b;",
    );
    assert!(m.contains("end to end flow"), "{m}");
    let (_, text) = analyze(&[B, &m]);
    let says = "flow sink 'f' on subcomponent 'b' is not referenced by any end-to-end flow";
    assert!(text.contains(says), "{text}");
}

// rivet: verifies REQ-HIR-NAMES-RESOLVE-OR-FAIL-001
#[test]
fn an_array_stays_one_when_it_is_refined() {
    let more = "system R
  end R;
  system implementation R.i
    subcomponents
      s : device B::Sensor[2];
  end R.i;
  system implementation R.j extends R.i
    subcomponents
      s : refined to device B::Sensor;
  end R.j;
  bus Light
  end Light;";
    weighs_18_kg(&[B, &system("B", more, "bus Light", "system R.j")]);
}
