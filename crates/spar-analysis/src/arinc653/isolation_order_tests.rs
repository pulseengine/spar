//! ARINC-PARTITION-ISOLATION does not depend on the order in which the two
//! ends of an access connection are written (REQ-ARINC-ISOLATION-ORDER-001).
//! The cases mix the order of the ends on an outer and an inner connection, the
//! case of a feature name, and processes nested up to 40 systems deep.

use crate::{Analysis, Severity, arinc653::Arinc653Analysis};
use spar_hir_def::{Name, file_item_tree, instance::SystemInstance, resolver::GlobalScope};

/// The ARINC-PARTITION-ISOLATION messages for `P::S.i`. All are Errors.
pub(super) fn isolation(src: &str) -> Vec<String> {
    let db = spar_hir_def::HirDefDatabase::default();
    let file = spar_base_db::SourceFile::new(&db, "order.aadl".to_string(), src.to_string());
    let scope = GlobalScope::from_trees(vec![file_item_tree(&db, file)]);
    let inst =
        SystemInstance::instantiate(&scope, &Name::new("P"), &Name::new("S"), &Name::new("i"));
    assert!(inst.component_count() > 5, "{:?}", inst.diagnostics);
    assert!(inst.diagnostics.is_empty(), "{:?}", inst.diagnostics);
    Arinc653Analysis
        .analyze(&inst)
        .into_iter()
        .filter(|d| d.message.contains("ARINC-PARTITION-ISOLATION"))
        .inspect(|d| assert_eq!(d.severity, Severity::Error))
        .map(|d| d.message)
        .collect()
}

/// `x <-> y`, or `y <-> x` when `reversed`.
fn access(x: &str, y: &str, reversed: bool) -> String {
    let (x, y) = if reversed { (y, x) } else { (x, y) };
    format!("data access {x} <-> {y};")
}

/// `q`, a process with a thread, is in a system `W`, and `S` holds what
/// `subcomponents`, `connections` and `bindings` say.
pub(super) fn model(process: &str, wrapper: &str, top: [&str; 3]) -> String {
    let [subcomponents, connections, bindings] = top;
    format!(
        "package P
public
  data Buf
  end Buf;
  virtual processor Part
  end Part;
  processor Cpu
  end Cpu;
  processor implementation Cpu.i
    subcomponents
      p1 : virtual processor Part;
      p2 : virtual processor Part;
  end Cpu.i;
  thread T
    features
      acc : requires data access Buf;
  end T;
  process Q
    features
      acc : requires data access Buf;
  end Q;
  process implementation Q.i
    subcomponents
      t : thread T;
    connections
      c : {process}
  end Q.i;
  system W
    features
      acc : requires data access Buf;
  end W;
  system implementation W.i
    subcomponents
      q : process Q.i;
      r : process Q.i;
    connections
      {wrapper}
  end W.i;
  process Store
    features
      out1 : provides data access Buf;
  end Store;
  process implementation Store.i
    subcomponents
      buf : data Buf;
    connections
      c : data access out1 <-> buf;
  end Store.i;
  system S
    features
      top : requires data access Buf;
  end S;
  system implementation S.i
    subcomponents
      cpu : processor Cpu.i;
      {subcomponents}
    connections
      {connections}
    properties
      {bindings}
  end S.i;
end P;
"
    )
}

pub(super) fn bind(partition: &str, process: &str) -> String {
    format!("Actual_Processor_Binding => (reference (cpu.{partition})) applies to {process};\n")
}

// rivet: verifies REQ-ARINC-ISOLATION-ORDER-001
#[test]
fn shared_data_is_found_for_every_order_of_the_ends() {
    let bindings = bind("p1", "a.q") + &bind("p1", "a.r") + &bind("p2", "b.q") + &bind("p2", "b.r");
    // One bit per connection: thread, wrapper, a, b.
    for order in 0..16 {
        let reversed = |bit: u32| order & (1 << bit) != 0;
        let found = isolation(&model(
            &access("acc", "t.acc", reversed(0)),
            &format!("c : {}", access("acc", "q.acc", reversed(1))),
            [
                "shared : data Buf; a : system W.i; b : system W.i;",
                &format!(
                    "x1 : {} x2 : {}",
                    access("shared", "a.acc", reversed(2)),
                    access("shared", "b.acc", reversed(3))
                ),
                &bindings,
            ],
        ));
        assert_eq!(found.len(), 1, "order {order:04b}: {found:#?}");
        assert!(found[0].contains("data 'shared'"), "{found:#?}");
        assert!(
            found[0].contains("'p1'") && found[0].contains("'p2'"),
            "{found:#?}"
        );
    }
}

// rivet: verifies REQ-ARINC-ISOLATION-ORDER-001
#[test]
fn a_branch_written_the_other_way_around_is_not_lost() {
    // One system holds a process of each partition, and only one of its two
    // inner connections has the order of the outer one.
    for reversed in [false, true] {
        let found = isolation(&model(
            "data access acc <-> t.acc;",
            &format!(
                "c1 : {} c2 : {}",
                access("acc", "q.acc", reversed),
                access("acc", "r.acc", !reversed)
            ),
            [
                "shared : data Buf; a : system W.i;",
                "x : data access shared <-> a.acc;",
                &(bind("p1", "a.q") + &bind("p2", "a.r")),
            ],
        ));
        assert_eq!(found.len(), 1, "reversed {reversed}: {found:#?}");
        assert!(found[0].contains("'q'") && found[0].contains("'r'"));
    }
}

// rivet: verifies REQ-ARINC-ISOLATION-ORDER-001
#[test]
fn data_provided_by_another_system_is_one_resource_in_every_order() {
    let bindings = bind("p1", "a.q") + &bind("p2", "b.q");
    for order in 0..4 {
        let found = isolation(&model(
            "data access t.acc <-> acc;",
            "c : data access acc <-> q.acc;",
            [
                "store : process Store.i; a : system W.i; b : system W.i;",
                &format!(
                    "x1 : {} x2 : {}",
                    access("store.out1", "a.acc", order & 1 != 0),
                    access("store.out1", "b.acc", order & 2 != 0)
                ),
                &bindings,
            ],
        ));
        assert_eq!(found.len(), 1, "order {order:02b}: {found:#?}");
        assert!(found[0].contains("data 'buf'"), "{found:#?}");
    }
}

/// Two processes, one per partition, each `levels` systems deep, use one
/// `shared` data. Every connection has the same order of its ends.
fn nested(levels: usize) -> String {
    let mut systems = String::new();
    for n in 1..=levels {
        let inner = match n {
            1 => "process Q.i".to_string(),
            _ => format!("system W{}.i", n - 1),
        };
        systems += &format!(
            "  system W{n}
    features
      acc : requires data access Buf;
  end W{n};
  system implementation W{n}.i
    subcomponents
      q : {inner};
    connections
      c : data access acc <-> q.acc;
  end W{n}.i;
"
        );
    }
    let process = vec!["q"; levels].join(".");
    let src = model(
        "data access acc <-> t.acc;",
        "c : data access acc <-> q.acc;",
        [
            &format!("shared : data Buf; a : system W{levels}.i; b : system W{levels}.i;"),
            "x1 : data access shared <-> a.acc; x2 : data access shared <-> b.acc;",
            &(bind("p1", &format!("a.{process}")) + &bind("p2", &format!("b.{process}"))),
        ],
    );
    src.replace("  system S\n", &(systems + "  system S\n"))
}

// rivet: verifies REQ-ARINC-ISOLATION-ORDER-001
#[test]
fn shared_data_is_found_at_any_nesting_depth() {
    // The semantic connections of the instance model end after 20 levels.
    let missed: Vec<usize> = [1, 20, 21, 40]
        .into_iter()
        .filter(|&levels| {
            let found = isolation(&nested(levels));
            !(found.len() == 1
                && found[0].contains("data 'shared'")
                && found[0].contains("'p1'")
                && found[0].contains("'p2'"))
        })
        .collect();
    assert!(missed.is_empty(), "missed at these depths: {missed:?}");
}

// rivet: verifies REQ-ARINC-ISOLATION-ORDER-001
#[test]
fn an_access_feature_spelled_in_another_case_is_the_same_feature() {
    let found = isolation(&model(
        "data access acc <-> t.acc;",
        "c : data access ACC <-> q.acc;",
        [
            "shared : data Buf; a : system W.i; b : system W.i;",
            "x1 : data access shared <-> a.acc; x2 : data access shared <-> b.acc;",
            &(bind("p1", "a.q") + &bind("p2", "b.q")),
        ],
    ));
    assert_eq!(found.len(), 1, "{found:#?}");
}

// rivet: verifies REQ-ARINC-ISOLATION-ORDER-001
#[test]
fn doubled_connections_on_every_level_end() {
    // Two features and four connections on each of 40 levels are 2 to the
    // power of 40 paths. Without a memory of the ends seen, this never ends.
    let doubled = nested(40)
        .replace(
            "      acc : requires data access Buf;\n  end W",
            "      acc : requires data access Buf;\n      acc2 : requires data access Buf;\n  end W",
        )
        .replace(
            "      c : data access acc <-> q.acc;\n  end W",
            "      c1 : data access q.acc <-> acc;
      c2 : data access q.acc <-> acc2;
      c3 : data access q.acc2 <-> acc;
      c4 : data access q.acc2 <-> acc2;\n  end W",
        )
        // The process, in W and in W1, has only one.
        .replacen("      c3 : data access q.acc2 <-> acc;\n", "", 2)
        .replacen("      c4 : data access q.acc2 <-> acc2;\n", "", 2);
    let found = isolation(&doubled);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].contains("data 'shared'"), "{found:#?}");
}

// rivet: verifies REQ-ARINC-ISOLATION-ORDER-001
#[test]
fn data_that_the_root_requires_is_one_resource_in_every_order() {
    let bindings = bind("p1", "a.q") + &bind("p2", "b.q");
    for order in 0..4 {
        let found = isolation(&model(
            "data access acc <-> t.acc;",
            "c : data access acc <-> q.acc;",
            [
                "a : system W.i; b : system W.i;",
                &format!(
                    "x1 : {} x2 : {}",
                    access("top", "a.acc", order & 1 != 0),
                    access("top", "b.acc", order & 2 != 0)
                ),
                &bindings,
            ],
        ));
        assert_eq!(found.len(), 1, "order {order:02b}: {found:#?}");
        assert!(found[0].contains("system 'S.i' is shared"), "{found:#?}");
    }
}

// rivet: verifies REQ-ARINC-ISOLATION-ORDER-001
#[test]
fn processes_are_named_in_the_order_of_the_connection() {
    let bindings = bind("p1", "store") + &bind("p2", "b.q");
    for reversed in [false, true] {
        let found = isolation(&model(
            "data access acc <-> t.acc;",
            "c : data access acc <-> q.acc;",
            [
                "store : process Store.i; b : system W.i;",
                &format!("x : {}", access("store.out1", "b.acc", reversed)),
                &bindings,
            ],
        ));
        let store = "process 'store' (partition 'p1')";
        let user = "process 'q' (partition 'p2')";
        let users = match reversed {
            false => format!("{store}, {user}"),
            true => format!("{user}, {store}"),
        };
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(found[0].contains("data 'buf'"), "{found:#?}");
        assert!(found[0].contains(&users), "{users}: {found:#?}");
    }
}

// rivet: verifies REQ-ARINC-ISOLATION-ORDER-001
#[test]
fn two_features_of_one_system_are_two_data() {
    // `acc` leads to partition p1 and `other` to p2. Nothing is shared.
    let src = model(
        "data access acc <-> t.acc;",
        "c1 : data access q.acc <-> acc; c2 : data access other <-> r.acc;",
        [
            "d1 : data Buf; d2 : data Buf; a : system W.i;",
            "x1 : data access d1 <-> a.acc; x2 : data access d2 <-> a.other;",
            &(bind("p1", "a.q") + &bind("p2", "a.r")),
        ],
    )
    .replace(
        "  end W;",
        "    other : requires data access Buf;\n  end W;",
    );
    assert!(isolation(&src).is_empty());
}

// rivet: verifies REQ-ARINC-ISOLATION-ORDER-001
#[test]
fn data_of_one_partition_is_not_reported_in_any_order() {
    // Two data components, each used by one partition.
    let bindings = bind("p1", "a.q") + &bind("p2", "b.q");
    for order in 0..8 {
        let reversed = |bit: u32| order & (1 << bit) != 0;
        let found = isolation(&model(
            "data access acc <-> t.acc;",
            &format!("c : {}", access("acc", "q.acc", reversed(0))),
            [
                "d1 : data Buf; d2 : data Buf; a : system W.i; b : system W.i;",
                &format!(
                    "x1 : {} x2 : {}",
                    access("d1", "a.acc", reversed(1)),
                    access("d2", "b.acc", reversed(2))
                ),
                &bindings,
            ],
        ));
        assert!(found.is_empty(), "order {order:03b}: {found:#?}");
    }
}
