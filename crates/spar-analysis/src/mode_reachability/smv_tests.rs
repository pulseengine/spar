//! The NuSMV export of mode state machines has the triggers as free inputs
//! (REQ-MODES-SMV-TRIGGERS-001). A mode is left only
//! when a trigger of one of its transitions is present.
//!
//! NuSMV is not run here. The tests read the exported TRANS constraint with the
//! small evaluator below, and check names against the rules of its manual.

use std::collections::BTreeSet;

use crate::mode_reachability::export_smv;
use spar_hir_def::{Name, file_item_tree, instance::SystemInstance, resolver::GlobalScope};

/// The export for `M::S.i`, without its comments.
fn export(src: &str) -> String {
    export_with_comments(src)
        .lines()
        .map(|l| l.split("--").next().unwrap().trim_end().to_string() + "\n")
        .collect()
}

fn export_with_comments(src: &str) -> String {
    let db = spar_hir_def::HirDefDatabase::default();
    let file = spar_base_db::SourceFile::new(&db, "modes.aadl".to_string(), src.to_string());
    let scope = GlobalScope::from_trees(vec![file_item_tree(&db, file)]);
    let inst =
        SystemInstance::instantiate(&scope, &Name::new("M"), &Name::new("S"), &Name::new("i"));
    assert!(inst.diagnostics.is_empty(), "{:?}", inst.diagnostics);
    export_smv(&inst)
}

/// A system type `S` with these features and modes.
fn system(features: &str, modes: &str) -> String {
    format!(
        "package M
public
  system S
    features
      {features}
    modes
      {modes}
  end S;
  system implementation S.i
  end S.i;
end M;
"
    )
}

/// One exported state machine.
struct Machine {
    module: String,
    modes: Vec<String>,
    inputs: Vec<String>,
    trans: String,
}

fn machines(smv: &str) -> Vec<Machine> {
    smv.split("MODULE ")
        .skip(1)
        .filter(|text| !text.starts_with("main"))
        .map(|text| {
            let after = |word: &str| text.split_once(word).map(|(_, rest)| rest);
            let modes = after("state : {").expect("a state variable");
            Machine {
                module: text.lines().next().unwrap().trim().to_string(),
                modes: modes
                    .split('}')
                    .next()
                    .unwrap()
                    .split(',')
                    .map(|m| m.trim().to_string())
                    .collect(),
                inputs: after("IVAR")
                    .unwrap_or("")
                    .lines()
                    .filter_map(|l| l.trim().strip_suffix(" : boolean;"))
                    .map(str::to_string)
                    .collect(),
                trans: after("TRANS")
                    .expect("a TRANS constraint")
                    .split("SPEC")
                    .next()
                    .unwrap()
                    .to_string(),
            }
        })
        .collect()
}

fn one_machine(src: &str) -> Machine {
    let mut all = machines(&export(src));
    assert_eq!(all.len(), 1);
    all.remove(0)
}

impl Machine {
    /// The modes that can follow `mode` when exactly the inputs `present` are
    /// true.
    fn next(&self, mode: &str, present: &[&str]) -> Vec<&str> {
        for input in present {
            assert!(
                self.inputs.iter().any(|i| i == input),
                "trigger {input} is not an input variable: {:?}",
                self.inputs
            );
        }
        let allowed = |next: &str| {
            let mut tokens = Vec::new();
            let mut word = String::new();
            for c in self.trans.replace("next(state)", "NEXT").chars() {
                if c.is_ascii_alphanumeric() || c == '_' {
                    word.push(c);
                    continue;
                }
                if !word.is_empty() {
                    tokens.push(std::mem::take(&mut word));
                }
                if !c.is_whitespace() {
                    tokens.push(c.to_string());
                }
            }
            if !word.is_empty() {
                tokens.push(word);
            }
            tokens.reverse();
            let value = or(&mut tokens, &|name: &str| match name {
                "state" => mode.to_string(),
                "NEXT" => next.to_string(),
                _ if self.inputs.iter().any(|i| i == name) => present.contains(&name).to_string(),
                _ => name.to_string(),
            });
            assert!(tokens.is_empty(), "not read to the end: {tokens:?}");
            value
        };
        self.modes
            .iter()
            .map(String::as_str)
            .filter(|m| allowed(m))
            .collect()
    }
}

type Value<'a> = &'a dyn Fn(&str) -> String;

// Tokens are read from the end of the vector.
fn or(tokens: &mut Vec<String>, value: Value) -> bool {
    let mut result = and(tokens, value);
    while tokens.last().is_some_and(|t| t == "|") {
        tokens.pop();
        result |= and(tokens, value);
    }
    result
}

fn and(tokens: &mut Vec<String>, value: Value) -> bool {
    let mut result = atom(tokens, value);
    while tokens.last().is_some_and(|t| t == "&") {
        tokens.pop();
        result &= atom(tokens, value);
    }
    result
}

fn atom(tokens: &mut Vec<String>, value: Value) -> bool {
    let token = tokens.pop().expect("an expression");
    match token.as_str() {
        "!" => !atom(tokens, value),
        "(" => {
            let result = or(tokens, value);
            assert_eq!(tokens.pop().as_deref(), Some(")"));
            result
        }
        name if tokens.last().is_some_and(|t| t == "=") => {
            tokens.pop();
            value(name) == value(&tokens.pop().expect("a value"))
        }
        name => value(name).parse().expect("a boolean input"),
    }
}

const THREE_MODES: &str = "Idle : initial mode;
      Armed : mode;
      Cut : mode;
      go : Idle -[sw]-> Armed;
      cut_it : Armed -[fault]-> Cut;
      reset : Cut -[sw]-> Idle;";

// rivet: verifies REQ-MODES-SMV-TRIGGERS-001
#[test]
fn a_transition_needs_its_trigger() {
    let m = one_machine(&system(
        "sw : in event port; fault : in event port;",
        THREE_MODES,
    ));
    assert_eq!(m.inputs, ["sw", "fault"]);
    // Without its trigger every mode stays, and is not a deadlock.
    assert_eq!(m.next("Idle", &[]), ["Idle"]);
    assert_eq!(m.next("Idle", &["fault"]), ["Idle"]);
    assert_eq!(m.next("Idle", &["sw"]), ["Armed"]);
    assert_eq!(m.next("Idle", &["sw", "fault"]), ["Armed"]);
    assert_eq!(m.next("Armed", &["sw"]), ["Armed"]);
    assert_eq!(m.next("Armed", &["fault"]), ["Cut"]);
    assert_eq!(m.next("Cut", &["fault"]), ["Cut"]);
    assert_eq!(m.next("Cut", &["sw"]), ["Idle"]);
}

// rivet: verifies REQ-MODES-SMV-TRIGGERS-001
#[test]
fn two_possible_transitions_are_a_choice_between_exactly_those() {
    let m = one_machine(&system(
        "a : in event port; b : in event port;",
        "Idle : initial mode;
      Left : mode;
      Right : mode;
      t1 : Idle -[a]-> Left;
      t2 : Idle -[b]-> Right;",
    ));
    assert_eq!(m.next("Idle", &[]), ["Idle"]);
    assert_eq!(m.next("Idle", &["a"]), ["Left"]);
    assert_eq!(m.next("Idle", &["b"]), ["Right"]);
    assert_eq!(m.next("Idle", &["a", "b"]), ["Left", "Right"]);
    // No transition leaves these.
    assert_eq!(m.next("Left", &["a", "b"]), ["Left"]);
}

// rivet: verifies REQ-MODES-SMV-TRIGGERS-001
#[test]
fn any_one_of_several_triggers_is_enough() {
    let m = one_machine(&system(
        "a : in event port; b : in event port;",
        "Idle : initial mode;
      Busy : mode;
      IDLE -[a, B]-> busy;
      Busy -[b]-> Idle;",
    ));
    assert_eq!(m.inputs, ["a", "B"]);
    assert_eq!(m.next("Idle", &[]), ["Idle"]);
    assert_eq!(m.next("Idle", &["a"]), ["Busy"]);
    assert_eq!(m.next("Idle", &["B"]), ["Busy"]);
    // `b` is the same trigger as `B`.
    assert_eq!(m.next("Busy", &["B"]), ["Idle"]);
}

// rivet: verifies REQ-MODES-SMV-TRIGGERS-001
#[test]
fn a_transition_without_a_trigger_may_be_taken_and_may_wait() {
    let m = one_machine(&system(
        "a : in event port;",
        "Idle : initial mode;
      Left : mode;
      Right : mode;
      free : Idle -[]-> Left;
      t2 : Idle -[a]-> Right;
      Left -[]-> Idle;",
    ));
    // One without a name has the names of its modes.
    assert_eq!(m.inputs, ["free", "a", "Left_to_Idle"]);
    assert_eq!(m.next("Left", &[]), ["Left"]);
    assert_eq!(m.next("Left", &["Left_to_Idle"]), ["Idle"]);
    assert_eq!(m.next("Idle", &[]), ["Idle"]);
    assert_eq!(m.next("Idle", &["free"]), ["Left"]);
    assert_eq!(m.next("Idle", &["a"]), ["Right"]);
    assert_eq!(m.next("Idle", &["a", "free"]), ["Left", "Right"]);
}

// rivet: verifies REQ-MODES-SMV-TRIGGERS-001
#[test]
fn a_transition_to_a_mode_that_is_not_declared_is_left_out_and_named() {
    let src = system(
        "a : in event port; b : in event port;",
        "Idle : initial mode;
      Busy : mode;
      bad : Idle -[a]-> Nowhere;
      good : Idle -[b]-> Busy;",
    );
    let m = one_machine(&src);
    assert_eq!(m.inputs, ["b"]);
    assert_eq!(m.next("Idle", &["b"]), ["Busy"]);
    let smv = export_with_comments(&src);
    assert!(
        smv.contains("-- NOT TRANSLATED: transition bad: Idle -> Nowhere"),
        "{smv}"
    );
}

// rivet: verifies REQ-MODES-SMV-TRIGGERS-001
#[test]
fn only_reachable_modes_are_claimed_reachable() {
    let smv = export_with_comments(&system(
        "a : in event port;",
        "Idle : initial mode;
      Busy : mode;
      Lost : mode;
      Idle -[a]-> Busy;
      Lost -[a]-> Idle;",
    ));
    let claims: Vec<&str> = smv
        .lines()
        .filter_map(|l| l.trim().strip_prefix("SPEC ")?.split("  --").next())
        .collect();
    assert_eq!(claims, ["EF (state = Busy)", "EF (S_i.state = Busy)"]);
    assert!(
        smv.contains("-- UNREACHABLE: state = Lost can never"),
        "{smv}"
    );
}

// rivet: verifies REQ-MODES-SMV-TRIGGERS-001
#[test]
fn names_are_valid_and_distinct_with_several_machines() {
    // `S.i/a/b_c` and `S.i/a_b_c` flatten to one name, a trigger is named like a mode,
    // and a mode is named like the state variable or a reserved word.
    let smv = export(
        "package M
public
  thread T
    features
      done : out event port;
  end T;
  process Q
    features
      state : in event port;
      fault : in event port;
    modes
      state : initial mode;
      EF : mode;
      fault : mode;
      state -[fault]-> EF;
      EF -[state]-> fault;
  end Q;
  process implementation Q.i
  end Q.i;
  process R
  end R;
  process implementation R.i
    subcomponents
      t : thread T;
    modes
      fault : initial mode;
      Off : mode;
      fault -[t.done]-> Off;
  end R.i;
  system A
  end A;
  system implementation A.i
    subcomponents
      b_c : process Q.i;
  end A.i;
  system S
  end S;
  system implementation S.i
    subcomponents
      a : system A.i;
      a_b_c : process R.i;
  end S.i;
end M;
",
    );
    let machines = machines(&smv);
    assert_eq!(machines.len(), 2);
    let main = smv.split_once("MODULE main").unwrap().1;
    let instances: Vec<(&str, &str)> = main
        .lines()
        .filter_map(|l| l.trim().strip_suffix(';')?.split_once(" : "))
        .collect();
    assert_eq!(instances.len(), 2, "{main}");

    let constants: BTreeSet<&str> = machines
        .iter()
        .flat_map(|m| m.modes.iter().map(String::as_str))
        .collect();
    // `fault` is one constant that both machines use.
    assert_eq!(constants.len(), 4, "{constants:?}");
    let valid = |name: &str| {
        assert!(
            name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_$#-".contains(c)),
            "not an identifier: {name}"
        );
        assert!(
            !["state", "main", "EF", "next", "self"].contains(&name),
            "reserved: {name}"
        );
    };
    let mut global = constants.clone();
    for (instance, module) in instances {
        assert!(machines.iter().any(|m| m.module == module), "{module}");
        for name in [instance, module] {
            valid(name);
            assert!(global.insert(name), "{name} is used twice");
        }
    }
    for m in &machines {
        m.modes.iter().for_each(|name| valid(name));
        let mut local = global.clone();
        for name in &m.inputs {
            valid(name);
            assert!(local.insert(name), "{name} is used twice");
        }
        // Every machine still moves on its own trigger.
        let input = m.inputs[0].as_str();
        assert_eq!(m.next(&m.modes[0], &[]), [m.modes[0].as_str()]);
        assert_eq!(m.next(&m.modes[0], &[input]), [m.modes[1].as_str()]);
    }
}
