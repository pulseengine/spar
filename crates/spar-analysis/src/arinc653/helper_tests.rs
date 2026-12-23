//! The parts of the arinc653 checks that a whole model does not reach.

use spar_hir_def::{file_item_tree, resolver::GlobalScope};

use super::*;

/// `S.i` with an array `a` of two systems, each with an array `q` of two
/// processes. Both arrays are connected by the name of the whole array.
fn arrays() -> SystemInstance {
    let src = "package P
public
  data Buf
  end Buf;
  process Q
    features
      acc : requires data access Buf;
  end Q;
  system W
    features
      acc : requires data access Buf;
      free : requires data access Buf;
  end W;
  system implementation W.i
    subcomponents
      q : process Q [2];
    connections
      c : data access q.acc <-> acc;
  end W.i;
  system S
  end S;
  system implementation S.i
    subcomponents
      shared : data Buf;
      a : system W.i [2];
    connections
      x : data access shared <-> a.acc;
  end S.i;
end P;
";
    let db = spar_hir_def::HirDefDatabase::default();
    let file = spar_base_db::SourceFile::new(&db, "arrays.aadl".to_string(), src.to_string());
    let scope = GlobalScope::from_trees(vec![file_item_tree(&db, file)]);
    let inst =
        SystemInstance::instantiate(&scope, &Name::new("P"), &Name::new("S"), &Name::new("i"));
    assert!(inst.diagnostics.is_empty(), "{:?}", inst.diagnostics);
    inst
}

fn first_of_the_array(inst: &SystemInstance) -> ComponentInstanceIdx {
    let found = inst
        .all_components()
        .find(|(_, c)| c.name.as_str() == "a[1]");
    found.expect("an element a[1]").0
}

// rivet: verifies REQ-ARINC-ISOLATION-ORDER-001
#[test]
fn a_connection_to_an_array_leads_to_every_element() {
    let inst = arrays();
    let ends = innermost_ends(&inst, (first_of_the_array(&inst), Name::new("ACC")));
    let names: Vec<&str> = ends
        .iter()
        .map(|(c, _)| inst.component(*c).name.as_str())
        .collect();
    assert_eq!(names, ["q[1]", "q[2]"]);
}

// rivet: verifies REQ-ARINC-ISOLATION-ORDER-001
#[test]
fn an_element_of_a_connected_array_is_connected() {
    let inst = arrays();
    let a = first_of_the_array(&inst);
    assert!(connected_outside(&inst, a, &Name::new("acc")));
    assert!(!connected_outside(&inst, a, &Name::new("free")));
    assert!(connected_outside(&inst, inst.root, &Name::new("free")));
}
