//! A short model can expand without practical bound, so instantiation takes a
//! limit (REQ-INSTANCE-LIMIT-001). Each way to multiply has a case here, with
//! an input that could not finish if the limit did not stop it.

use spar_hir_def::feature_group::expand_feature_group;
use spar_hir_def::instance::{SystemInstance, SystemOperationMode, TooManyInstances};
use spar_hir_def::{GlobalScope, HirDefDatabase, Name, file_item_tree};

fn scope(body: &str) -> GlobalScope {
    let source = format!("package P\npublic\n{body}\nend P;\n");
    let parsed = spar_syntax::parse(&source);
    assert!(parsed.ok(), "{:?}\n{source}", parsed.errors());
    let db = HirDefDatabase::default();
    let file = spar_base_db::SourceFile::new(&db, "p.aadl".to_string(), source);
    GlobalScope::from_trees(vec![file_item_tree(&db, file)])
}

fn instantiate(body: &str, limit: usize) -> Result<SystemInstance, TooManyInstances> {
    let scope = scope(body);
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

/// The model has exactly `total` instances: allowed at that limit, refused one
/// below it with a message that names the limit.
fn has_exactly(total: usize, what: &str, body: &str) {
    if let Err(e) = instantiate(body, total) {
        panic!("{what}: {e}, and it has {total}");
    }
    let limit = total - 1;
    let Err(e) = instantiate(body, limit) else {
        panic!("{what}: {limit} is one below its {total} instances, and was allowed");
    };
    assert_eq!(e, TooManyInstances { limit }, "{what}");
    let text = format!("more than {limit} instances");
    assert!(e.to_string().contains(&text), "{what}: {e}");
}

// rivet: verifies REQ-INSTANCE-LIMIT-001
#[test]
fn each_kind_of_instance_counts_once() {
    let transitions = "      t1 : on -[ go ]-> off;\n      t2 : off -[ go ]-> on;\n";
    let modes = "      on : initial mode;\n      off : mode;\n      idle : mode;\n";
    let end_to_end = "    flows\n      e : end to end flow a.f1 -> c1 -> b.f3;\n";
    let connections = "    connections\n      c1 : port a.o -> b.i;\n      c2 : port a.o -> b.i;\n";
    let sources = "    flows\n      f1 : flow source o;\n      f2 : flow source o;\n";
    let sink = "    flows\n      f3 : flow sink i;\n";
    let mut model = format!(
        "  data Num
  end Num;
  device A
    features
      o : out data port Num;
      go : in event port;
{sources}    modes
{modes}{transitions}  end A;
  device B
    features
      i : in data port Num;
{sink}  end B;
  system Top
  end Top;
  system implementation Top.i
    subcomponents
      a : device A;
      b : device B;
{connections}{end_to_end}  end Top.i;"
    );
    // Three components, three features, and what the steps below take away.
    // A data type on a port adds nothing.
    let mut total = 17;
    has_exactly(total, "all kinds", &model);
    for (what, text, number) in [
        ("without the end-to-end flow", end_to_end, 1),
        ("without connections", connections, 2),
        ("without transitions", transitions, 2),
        ("without modes", &format!("    modes\n{modes}"), 3),
        ("without the flow sources", sources, 2),
        ("without the flow sink", sink, 1),
    ] {
        assert_eq!(model.matches(text).count(), 1, "{what}");
        model = model.replace(text, "");
        total -= number;
        has_exactly(total, what, &model);
    }
    assert_eq!(total, 6);
}

// rivet: verifies REQ-INSTANCE-LIMIT-001
#[test]
fn members_of_a_group_count_once_each() {
    let model = |members: &str| {
        format!(
            "  feature group G
    features
{members}  end G;
  device D
    features
      g : feature group G;
  end D;
  system Top
  end Top;
  system implementation Top.i
    subcomponents
      d : device D;
  end Top.i;"
        )
    };
    // Two components, the feature, and the group behind it.
    let port = "      p : in data port;\n";
    has_exactly(5, "a port", &model(port));
    let ports = [port, "      q : in data port;\n      r : out data port;\n"].concat();
    has_exactly(7, "three ports", &model(&ports));
    let bare = "      g1 : feature group;\n      g2 : feature group;\n";
    has_exactly(6, "two groups without a type", &model(bare));
}

/// Two connections from the port of the root to the same port inside, or the
/// other way around. Each has 2^7 paths.
fn from_the_root(width: usize, depth: usize, up: bool) -> String {
    let fan = fan(width, depth);
    let levels = fan.split("  device S\n").next().expect("the levels");
    let model = format!(
        "{levels}  system Top
    features
      i : in data port;
  end Top;
  system implementation Top.i
    subcomponents
      s : system L0.i;
    connections
      c : port i -> s.i;
      d : port i -> s.i;
  end Top.i;"
    );
    match up {
        true => model
            .replace("in data port", "out data port")
            .replace("port i -> s.i", "port s.i -> i"),
        false => model,
    }
}

// rivet: verifies REQ-INSTANCE-LIMIT-001
#[test]
fn paths_to_a_port_of_the_root_add_up() {
    for up in [false, true] {
        let model = from_the_root(2, 8, up);
        let inst = instantiate(&model, 256).expect("exactly at the limit");
        assert_eq!(inst.semantic_connections.len(), 256, "up: {up}");
        // The first connection fits, the second is one too many.
        let e = instantiate(&model, 255).expect_err("one over the limit");
        assert_eq!(e, TooManyInstances { limit: 255 }, "up: {up}");
        refused(&from_the_root(10, 19, up));
    }
}

/// `length` groups, each made from the next by `link`.
fn chain(length: usize, link: impl Fn(usize) -> String) -> Vec<String> {
    let groups: String = (0..length)
        .map(|n| match n + 1 == length {
            true => format!(
                "  feature group G{n}\n    features\n      last : in data port;\n  end G{n};\n"
            ),
            false => format!("  feature group G{n}{}  end G{n};\n", link(n + 1)),
        })
        .collect();
    let [package, first] = ["P", "G0"].map(Name::new);
    expand_feature_group(&scope(&groups), &package, &first, false)
        .iter()
        .map(|f| f.name.to_string())
        .collect()
}

/// A group of groups is followed for eleven levels, whichever way they are
/// linked, so a chain that never ends is cut off there.
// rivet: verifies REQ-INSTANCE-LIMIT-001
#[test]
fn groups_are_followed_for_eleven_levels() {
    let nested = |n| format!("\n    features\n      g : feature group G{n};\n");
    let extended = |n| format!(" extends G{n}\n");
    let inverse = |n| format!("\n    inverse of G{n}\n");
    let links: [(&str, &dyn Fn(usize) -> String); 3] = [
        ("nested", &nested),
        ("extends", &extended),
        ("inverse of", &inverse),
    ];
    for (what, link) in links {
        assert_eq!(chain(11, link), ["last"], "{what}");
        assert!(chain(12, link).is_empty(), "{what}");
    }
}

/// The two steps that `try_instantiate` runs with its limit can be run again
/// without one, and give the same.
#[test]
fn the_steps_without_a_limit_give_the_same() {
    let mut inst = instantiate(&modal(3, 2), 1000).expect("small");
    let modes = std::mem::take(&mut inst.system_operation_modes);
    inst.compute_soms();
    let names = |modes: &[SystemOperationMode]| -> Vec<String> {
        modes.iter().map(|m| m.name.to_string()).collect()
    };
    assert_eq!(modes.len(), 8);
    assert_eq!(names(&inst.system_operation_modes), names(&modes));

    let model = group_connections(1, "");
    let mut inst = instantiate(&model, 1000).expect("small");
    inst.semantic_connections.clear();
    inst.expand_feature_group_connections(&scope(&model));
    let names: Vec<_> = inst
        .semantic_connections
        .iter()
        .map(|c| c.name.to_string())
        .collect();
    let expected: Vec<_> = (0..10).map(|n| format!("c0.s{n}")).collect();
    assert_eq!(names, expected);
}
