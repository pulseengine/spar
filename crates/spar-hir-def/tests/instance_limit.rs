//! A short model can expand without practical bound, so instantiation takes a
//! limit (REQ-INSTANCE-LIMIT-001). Each way to multiply has a case here, with
//! an input that could not finish if the limit did not stop it.

use spar_hir_def::instance::{SystemInstance, TooManyInstances};
use spar_hir_def::{GlobalScope, HirDefDatabase, Name, file_item_tree};

fn instantiate(body: &str, limit: usize) -> Result<SystemInstance, TooManyInstances> {
    let source = format!("package P\npublic\n{body}\nend P;\n");
    let parsed = spar_syntax::parse(&source);
    assert!(parsed.ok(), "{:?}\n{source}", parsed.errors());
    let db = HirDefDatabase::default();
    let file = spar_base_db::SourceFile::new(&db, "p.aadl".to_string(), source);
    let scope = GlobalScope::from_trees(vec![file_item_tree(&db, file)]);
    let [package, ty, imp] = ["P", "Top", "i"].map(Name::new);
    SystemInstance::try_instantiate(&scope, &package, &ty, &imp, limit)
}

fn refused(body: &str) {
    match instantiate(body, 1000) {
        Err(e) => assert_eq!(e, TooManyInstances { limit: 1000 }),
        Ok(inst) => panic!("expanded to {} components", inst.component_count()),
    }
}

const ARRAY: &str = "\
  device D
  end D;
  system Top
  end Top;
  system implementation Top.i
    subcomponents
      d : device D [9];
  end Top.i;";

// rivet: verifies REQ-INSTANCE-LIMIT-001
#[test]
fn the_limit_itself_is_allowed() {
    // The root and nine devices.
    let inst = instantiate(ARRAY, 10).expect("exactly at the limit");
    assert_eq!(inst.component_count(), 10);
    let e = instantiate(ARRAY, 9).expect_err("one over the limit");
    assert_eq!(e, TooManyInstances { limit: 9 });
    assert!(e.to_string().contains("more than 9 instances"), "{e}");
}

// rivet: verifies REQ-INSTANCE-LIMIT-001
#[test]
fn a_large_component_array() {
    refused(&ARRAY.replace("[9]", "[4000000000]"));
}

// rivet: verifies REQ-INSTANCE-LIMIT-001
#[test]
fn a_large_feature_array() {
    refused(
        "  device D
    features
      f : in data port [4000000000];
  end D;
  system Top
  end Top;
  system implementation Top.i
    subcomponents
      d : device D;
  end Top.i;",
    );
}

/// 60 levels of `body(level)`, with `Top` above them.
fn levels(body: impl Fn(usize) -> String, top: &str) -> String {
    let levels: String = (0..60).map(body).collect();
    format!("{levels}{top}")
}

// rivet: verifies REQ-INSTANCE-LIMIT-001
#[test]
fn two_subcomponents_per_level() {
    refused(&levels(
        |n| {
            let next = n + 1;
            format!(
                "  system L{n}\n  end L{n};\n  system implementation L{n}.i\n{}  end L{n}.i;\n",
                if n == 59 {
                    String::new()
                } else {
                    format!(
                        "    subcomponents\n      a : system L{next}.i;\n      b : system L{next}.i;\n"
                    )
                }
            )
        },
        "  system Top\n  end Top;\n  system implementation Top.i\n    subcomponents\n      s : system L0.i;\n  end Top.i;",
    ));
}

/// Groups with ten members per level, so the tenth level has 10^10. The
/// expansion itself goes no deeper than that.
fn groups(members: &str) -> String {
    (0..10)
        .map(|n| {
            let lines: String = (0..10)
                .map(|m| match n {
                    9 => members.replace('#', &m.to_string()),
                    _ => format!("      g{m} : feature group G{};\n", n + 1),
                })
                .collect();
            let features = if lines.is_empty() {
                ""
            } else {
                "    features\n"
            };
            format!("  feature group G{n}\n{features}{lines}  end G{n};\n")
        })
        .collect()
}

// rivet: verifies REQ-INSTANCE-LIMIT-001
#[test]
fn nested_feature_groups() {
    let top = "  device D
    features
      g : feature group G0;
  end D;
  system Top
  end Top;
  system implementation Top.i
    subcomponents
      a : device D;
      b : device D;
    connections
      c : feature group a.g -> b.g;
  end Top.i;";
    refused(&format!("{}{top}", groups("      p# : in data port;\n")));
    // Groups without a single member take as long to walk.
    refused(&format!("{}{top}", groups("")));
}

fn arrays(size: usize) -> String {
    format!(
        "  device S
    features
      o : out data port;
  end S;
  device R
    features
      i : in data port;
  end R;
  system Top
  end Top;
  system implementation Top.i
    subcomponents
      s : device S [{size}];
      r : device R [{size}];
    connections
      c : port s.o -> r.i;
  end Top.i;"
    )
}

// rivet: verifies REQ-INSTANCE-LIMIT-001
#[test]
fn every_element_connected_to_every_other() {
    // 82 instances, and 20 * 20 connections.
    let inst = instantiate(&arrays(20), 400).expect("exactly at the limit");
    assert_eq!(inst.semantic_connections.len(), 400);
    assert!(instantiate(&arrays(20), 399).is_err());
}

/// `width` connections per level from the outer port to the same inner one, so
/// the paths multiply while there is one component per level.
fn fan(width: usize, depth: usize) -> String {
    let mut out = String::new();
    for n in 0..depth {
        let inner = match n + 1 == depth {
            true => String::new(),
            false => {
                let next = n + 1;
                let connections: String = (0..width)
                    .map(|c| format!("      c{c} : port i -> s.i;\n"))
                    .collect();
                format!(
                    "    subcomponents\n      s : system L{next}.i;\n    connections\n{connections}"
                )
            }
        };
        out += &format!(
            "  system L{n}\n    features\n      i : in data port;\n  end L{n};\n  system implementation L{n}.i\n{inner}  end L{n}.i;\n"
        );
    }
    out + "  device S
    features
      o : out data port;
  end S;
  system Top
  end Top;
  system implementation Top.i
    subcomponents
      d : device S;
      s : system L0.i;
    connections
      c : port d.o -> s.i;
  end Top.i;"
}

// rivet: verifies REQ-INSTANCE-LIMIT-001
#[test]
fn connection_paths_that_multiply() {
    // Two connections on each of seven levels: 2^7 paths.
    let inst = instantiate(&fan(2, 8), 128).expect("exactly at the limit");
    assert_eq!(inst.semantic_connections.len(), 128);
    assert!(instantiate(&fan(2, 8), 127).is_err());
    refused(&fan(10, 19));
}
