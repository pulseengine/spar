//! The models that the tests of several analyses share.

use super::*;
use spar_hir_def::{GlobalScope, HirDefDatabase, Name, file_item_tree};

/// The instance of `S.i` in package `T` of the text.
pub(crate) fn instance_of(src: &str) -> SystemInstance {
    let db = HirDefDatabase::default();
    let file = spar_base_db::SourceFile::new(&db, "t.aadl".into(), src.to_string());
    let scope = GlobalScope::from_trees(vec![file_item_tree(&db, file)]);
    let [p, t, i] = ["T", "S", "i"].map(Name::new);
    let inst = SystemInstance::instantiate(&scope, &p, &t, &i);
    let faults: Vec<_> = inst.diagnostics.iter().filter(|d| !d.not_checked).collect();
    assert!(faults.is_empty(), "{faults:?}\n{src}");
    inst
}

/// Thread `a` runs for `time_a` every 10 ms and is bound to `on_a`; `b` too.
/// Processor `cpu` has the partitions `cpu.v1` and `cpu.v2` in it and `v3`
/// bound to it; `cpu2` has none.
pub(crate) fn partitioned(time_a: &str, time_b: &str, on_a: &str, on_b: &str) -> SystemInstance {
    instance_of(&format!(
        "package T
public
  thread Ta
    properties
      Period => 10 ms;
      Deadline => 10 ms;
      Compute_Execution_Time => {time_a};
  end Ta;
  thread Tb
    properties
      Period => 10 ms;
      Deadline => 10 ms;
      Compute_Execution_Time => {time_b};
  end Tb;
  process P
  end P;
  process implementation P.i
    subcomponents
      a : thread Ta;
      b : thread Tb;
  end P.i;
  virtual processor Part
  end Part;
  processor Cpu
  end Cpu;
  processor implementation Cpu.i
    subcomponents
      v1 : virtual processor Part;
      v2 : virtual processor Part;
  end Cpu.i;
  system S
  end S;
  system implementation S.i
    subcomponents
      cpu : processor Cpu.i;
      cpu2 : processor Cpu;
      v3 : virtual processor Part;
      p : process P.i;
    properties
      Actual_Processor_Binding => (reference (cpu)) applies to v3;
      Actual_Processor_Binding => (reference ({on_a})) applies to p.a;
      Actual_Processor_Binding => (reference ({on_b})) applies to p.b;
  end S.i;
end T;
"
    ))
}
