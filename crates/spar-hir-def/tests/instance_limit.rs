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

/// A name of 2000 characters.
fn long() -> String {
    "x".repeat(2000)
}

/// 600 components with `inside` in their type, `sub` on their declaration and
/// `top` after them: under the limit of 1000, and over 1 MiB if each has its
/// own copy of 2000 characters.
fn copies(inside: &str, sub: &str, top: &str) -> String {
    format!(
        "  device D\n{inside}\n  end D;
  system Top
  end Top;
  system implementation Top.i
    subcomponents
      d : device D [600]{sub};
{top}
  end Top.i;"
    )
}

// rivet: verifies REQ-INSTANCE-LIMIT-001
#[test]
fn data_copied_into_each_instance() {
    let long = long();
    let value = format!("Source_Text => \"{long}\"");
    let modes = |n| (0..n).map(|m| format!("m{m}")).collect::<Vec<_>>();
    let cases = [
        (
            "a property of the type",
            copies(&format!("    properties\n      {value};"), "", ""),
        ),
        (
            "a property of the declaration",
            copies("", &format!(" {{ {value}; }}"), ""),
        ),
        (
            "the name of a property",
            copies(
                &format!("    properties\n      My_Set::{long} => 1;"),
                "",
                "",
            ),
        ),
        (
            "the names of the ends of a connection",
            copies(
                "",
                "",
                &format!(
                    "    connections\n{}",
                    (0..600)
                        .map(|c| format!("      c{c} : port d.{long} -> d.{long};\n"))
                        .collect::<String>()
                ),
            )
            .replace("[600]", "[1]"),
        ),
        (
            "an inherited property",
            copies(
                "",
                "",
                &format!("    properties\n      Period => \"{long}\";"),
            ),
        ),
        (
            "a property that applies to a list",
            copies(
                "",
                "",
                &format!(
                    "    properties\n      {value} applies to {};",
                    vec!["d"; 600].join(", ")
                ),
            ),
        ),
        (
            "a message for each path that names nothing",
            copies(
                "",
                "",
                &format!(
                    "    properties\n      Period => 1 ms applies to {};",
                    vec![long.as_str(); 600].join(", ")
                ),
            ),
        ),
        (
            "an error model",
            copies(
                &format!(
                    "    annex EMV2 {{**\n      error propagations\n        {long} : out propagation {{ServiceError}};\n      end propagations;\n    **}};"
                ),
                "",
                "",
            ),
        ),
        (
            "a list of modes",
            copies(
                "",
                &format!(" in modes ({})", modes(100).join(", ")),
                &format!(
                    "    modes\n      m0 : initial mode;\n{}",
                    modes(100)[1..]
                        .iter()
                        .map(|m| format!("      {m} : mode;\n"))
                        .collect::<String>()
                ),
            ),
        ),
        (
            "a long name",
            copies("", "", "").replace("      d :", &format!("      {long} :")),
        ),
    ];
    for (what, model) in cases {
        match instantiate(&model, 1000) {
            Err(e) => assert!(e.to_string().contains("more than 1024 KiB"), "{what}: {e}"),
            Ok(_) => panic!("{what} was not counted"),
        }
        // The same model with short names and values is well under the limit.
        if let Err(e) = instantiate(&model.replace(&long, "x"), 100_000) {
            panic!("{what}: {e}");
        }
    }
}

/// `switching` components with two modes, then `steady` with one.
fn modal(switching: usize, steady: usize) -> String {
    format!(
        "  device A
    modes
      on : initial mode;
      off : mode;
  end A;
  device B
    modes
      run : initial mode;
  end B;
  system Top
  end Top;
  system implementation Top.i
    subcomponents
      a : device A [{switching}];
      b : device B [{steady}];
  end Top.i;"
    )
}

// rivet: verifies REQ-INSTANCE-LIMIT-001
#[test]
fn every_combination_of_modes_lists_every_component() {
    let inst = instantiate(&modal(3, 2), 1000).expect("eight combinations");
    let names: Vec<_> = inst
        .system_operation_modes
        .iter()
        .map(|m| &m.name)
        .collect();
    assert_eq!(names.len(), 8);
    assert_eq!(names[0], "on_on_on_run_run");
    assert_eq!(names[7], "off_off_off_run_run");
    for mode in &inst.system_operation_modes {
        assert_eq!(mode.mode_selections.len(), 5);
    }
    // 2^13 combinations of 213 components, with 440 instances.
    refused(&modal(13, 200));
    // With one more they are cut off at 10000, after the first 14.
    let inst = instantiate(&modal(14, 200), 2000).expect("cut off early");
    assert_eq!(inst.som_count(), 10_000);
    assert_eq!(inst.system_operation_modes[0].mode_selections.len(), 14);
}

// rivet: verifies REQ-INSTANCE-LIMIT-001
#[test]
fn exactly_the_combinations_allowed_are_not_cut_off() {
    // 10^4 combinations, then 30 components that each of them lists.
    let modes: String = (1..10).map(|m| format!("      m{m} : mode;\n")).collect();
    let model = |steady| modal(4, steady).replace("      off : mode;\n", &modes);
    let inst = instantiate(&model(1), 1000).expect("small enough");
    assert_eq!(inst.som_count(), 10_000);
    assert_eq!(inst.system_operation_modes[0].mode_selections.len(), 5);
    refused(&model(30));
}

/// `connections` connections between two groups that share ten members, where
/// the source has ten more.
fn group_connections(connections: usize, member: &str) -> String {
    let members = |letter: &str| -> String {
        (0..10)
            .map(|n| format!("      {letter}{n}{member} : in data port;\n"))
            .collect()
    };
    let all: String = (0..connections)
        .map(|c| format!("      c{c} : feature group a.g -> b.g;\n"))
        .collect();
    format!(
        "  feature group G
    features
{shared}{more}  end G;
  feature group H
    features
{shared}  end H;
  device A
    features
      g : feature group G;
  end A;
  device B
    features
      g : feature group H;
  end B;
  system Top
  end Top;
  system implementation Top.i
    subcomponents
      a : device A;
      b : device B;
    connections
{all}  end Top.i;",
        shared = members("s"),
        more = members("m"),
    )
}

// rivet: verifies REQ-INSTANCE-LIMIT-001
#[test]
fn members_of_connected_groups_count_matched_or_not() {
    let model = group_connections(10, "");
    let inst = instantiate(&model, 100_000).expect("no limit in reach");
    let unmatched = inst.diagnostics.iter();
    let unmatched = unmatched.filter(|d| d.message.contains("STPA-REQ-011"));
    let unmatched = unmatched.count();
    assert_eq!(unmatched, 100);
    let results = inst.semantic_connections.len() + unmatched;
    assert!(results >= 200, "{results}");
    assert!(instantiate(&model, results).is_ok(), "exactly at the limit");
    assert!(instantiate(&model, results - 1).is_err());
    // 800 results with 2000 characters each.
    refused(&group_connections(40, &long()));
}
