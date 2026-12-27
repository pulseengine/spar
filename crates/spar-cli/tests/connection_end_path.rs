//! A connection end with names between the first and the last, `a.g.x`: each of
//! them has to be a feature group. REQ-AADL-CONNECTION-END-PATH-001.
//!
//! What is right and wrong here was compared with OSATE 2.18.

use std::fs;
use std::process::Command;

/// Process `a` has the ports `o` and `z`, the feature groups `g`, `h` (with `g`
/// inside as `n`) and `gz`, and a thread `t`. `b.i` takes a `{ty}`.
fn model(conn: &str, ty: &str) -> String {
    format!(
        r#"package O
public
  data D4
    properties
      Data_Size => 4 Bytes;
  end D4;
  data D8
    properties
      Data_Size => 8 Bytes;
  end D8;
  feature group G
    features
      x : out data port D4;
  end G;
  feature group Z
    features
      z : out data port D4;
  end Z;
  feature group H
    features
      n : feature group G;
  end H;
  thread T
    features
      y : out data port D4;
      z : in data port D4;
  end T;
  process P
    features
      o : out data port D4;
      z : out data port D8;
      g : feature group G;
      h : feature group H;
      gz : feature group Z;
  end P;
  process implementation P.i
    subcomponents
      t : thread T;
  end P.i;
  system B
    features
      i : in data port {ty};
  end B;
  system S
    features
      so : out data port D4;
  end S;
  system implementation S.i
    subcomponents
      a : process P.i;
      b : system B;
    connections
      c1 : {conn};
  end S.i;
end O;
"#
    )
}

/// Whether spar passes the model, and what it says about connection `c1`.
fn analyze(name: &str, conn: &str, ty: &str) -> (bool, String) {
    let dir = std::env::temp_dir().join(format!("spar-end-path-{}-{name}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let file = dir.join("o.aadl");
    fs::write(&file, model(conn, ty)).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_spar"))
        .args(["analyze", "--root", "O::S.i"])
        .arg(&file)
        .output()
        .expect("spar runs");
    fs::remove_dir_all(&dir).unwrap();
    let text = String::from_utf8([out.stdout, out.stderr].concat()).unwrap();
    let about = text.lines().filter(|l| l.contains("'c1'"));
    (out.status.success(), about.collect::<Vec<_>>().join("\n"))
}

const NOT_COMPARED: &str = "the types at its two ends were not compared";

// rivet: verifies REQ-AADL-CONNECTION-END-PATH-001
#[test]
fn a_name_between_that_is_no_feature_group_is_an_error() {
    for (name, end, why) in [
        ("missing", "a.nosuch.x", "'a' has no feature group 'nosuch'"),
        (
            "thread",
            "a.t.y",
            "connect to a feature of 'a', and connect that to 't' inside 'a'",
        ),
        ("port", "a.o.x", "'o' is not a feature group"),
        ("last", "a.g.nosuch", "there is no 'nosuch' in it"),
        ("inner", "a.h.nosuch.x", "there is no 'nosuch' in it"),
        ("inner-port", "a.g.x.y", "'x' is not a feature group"),
    ] {
        for kind in ["port", "feature"] {
            let conn = format!("{kind} {end} -> b.i");
            let (ok, text) = analyze(&format!("{name}-{kind}"), &conn, "D4");
            assert_eq!(text.lines().count(), 1, "{conn}: {text}");
            let shown = format!("source '{end}': ");
            assert!(
                !ok && text.contains(&shown) && text.contains(why),
                "{conn}: {text}"
            );
        }
    }
}

// rivet: verifies REQ-AADL-CONNECTION-END-PATH-001
#[test]
fn a_path_through_feature_groups_is_accepted_and_its_types_are_not_compared() {
    // `gz.z` holds a D4 like `b.i`; the port `z` of `a` with a D8 is another.
    for (name, end) in [("one", "a.g.x"), ("two", "a.h.n.x"), ("same", "a.gz.z")] {
        let (ok, text) = analyze(name, &format!("feature {end} -> b.i"), "D4");
        assert!(
            ok && text.contains(NOT_COMPARED) && text.contains(end),
            "{end}: {text}"
        );
        assert_eq!(text.lines().count(), 1, "{end}: {text}");
    }
    let (ok, text) = analyze("other", "feature a.g.x -> b.i", "D8");
    assert!(ok && text.contains(NOT_COMPARED), "{text}");
    // Two names need no such note.
    let (ok, text) = analyze("plain", "port a.o -> b.i", "D4");
    assert!(ok && !text.contains(NOT_COMPARED), "{text}");
}

// rivet: verifies REQ-AADL-CONNECTION-END-PATH-001
#[test]
fn a_port_connection_into_a_feature_group_is_not_checked() {
    let (ok, text) = analyze("group-port", "port a.g.x -> b.i", "D4");
    assert!(ok && text.contains("OSATE 2.18 refuses it"), "{text}");
    assert!(text.contains("write a `feature` connection"), "{text}");
}
