//! ARINC-PARTITION-ISOLATION finds data that two partitions share through an
//! access feature that nothing outside is connected to
//! (REQ-ARINC-ISOLATION-ORDER-001). Such a feature is in no semantic
//! connection.

use super::isolation_order_tests::{bind, isolation, model};

// rivet: verifies REQ-ARINC-ISOLATION-ORDER-001
#[test]
fn partitions_behind_an_unconnected_feature_share_its_data() {
    // Nothing is connected to `a.acc`. `b.acc` has the same name and is.
    let bindings = bind("p1", "a.q") + &bind("p2", "a.r") + &bind("p1", "b.q");
    let top: [&str; 3] = [
        "shared : data Buf; a : system W.i; b : system X.i;",
        "x : data access shared <-> b.acc;",
        &bindings,
    ];
    let x = "  system X
    features
      acc : requires data access Buf;
  end X;
  system implementation X.i
    subcomponents
      q : process Q.i;
    connections
      c : data access acc <-> q.acc;
  end X.i;
  system S\n";
    let with = |wrapper: &str| {
        let src = model("data access acc <-> t.acc;", wrapper, top);
        isolation(&src.replace("  system S\n", x))
    };
    let found = with("c1 : data access acc <-> q.acc; c2 : data access r.acc <-> acc;");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].contains("system 'a' is shared"), "{found:#?}");
    assert!(found[0].contains("'p1'") && found[0].contains("'p2'"));
    // Control: only one of the two partitions uses it.
    let found = with("c1 : data access acc <-> q.acc;");
    assert!(found.is_empty(), "{found:#?}");
}

// rivet: verifies REQ-ARINC-ISOLATION-ORDER-001
#[test]
fn data_behind_an_unconnected_feature_is_the_same_data() {
    // p1 uses `buf` directly and p2 through `acc`, which `a` provides to
    // nothing. `d1` comes first and is used by p1 alone.
    let src = model(
        "data access acc <-> t.acc;",
        "x1 : data access d1 <-> q.acc;
      x2 : data access buf <-> q.acc;
      c1 : data access acc <-> buf;
      c2 : data access acc <-> r.acc;",
        [
            "a : system W.i;",
            "",
            &(bind("p1", "a.q") + &bind("p2", "a.r")),
        ],
    )
    .replace("    connections\n      \n", "")
    .replace(
        "      q : process Q.i;\n      r",
        "      d1 : data Buf;\n      buf : data Buf;\n      q : process Q.i;\n      r",
    );
    let found = isolation(&src);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].contains("data 'buf' is shared"), "{found:#?}");
}
