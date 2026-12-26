use super::*;
use spar_hir_def::standard_properties::all_standard_properties;
use spar_hir_def::{GlobalScope, HirDefDatabase, Name, file_item_tree};

fn instance(src: &str) -> SystemInstance {
    let db = HirDefDatabase::default();
    let file = spar_base_db::SourceFile::new(&db, "t.aadl".into(), src.to_string());
    let scope = GlobalScope::from_trees(vec![file_item_tree(&db, file)]);
    let [p, t, i] = ["T", "S", "i"].map(Name::new);
    SystemInstance::instantiate(&scope, &p, &t, &i)
}

/// The messages for a model whose thread `t` has the property association.
fn messages(association: &str) -> Vec<String> {
    let inst = instance(&format!(
        "package T\npublic\nthread W\nfeatures\no : out data port;\nend W;\n\
         process S\nend S;\nprocess implementation S.i\nsubcomponents\n\
         t : thread W {{ {association}; }};\nend S.i;\nend T;\n"
    ));
    let found = check(&inst);
    assert!(found.iter().all(|d| d.severity == Severity::Error));
    assert!(found.iter().all(|d| d.path == ["S.i", "t"]), "{found:?}");
    found.into_iter().map(|d| d.message).collect()
}

#[test]
fn a_value_nobody_can_read_is_an_error_with_its_reason() {
    for (association, reason) in [
        // A unit that is missing or unknown.
        ("Period => 10", "it has no unit"),
        ("Period => 10 msx", "the unit 'msx' is unknown"),
        ("Compute_Execution_Time => 1 ms .. 2", "it has no unit"),
        ("Code_Size => 10 ms", "the unit 'ms' is unknown"),
        (
            "SEI::GrossWeight => 5.0 stone",
            "the unit 'stone' is unknown",
        ),
        ("SEI::PowerBudget => 5.0 MW", "the unit 'MW' is unknown"),
        (
            "Spar_Power::Power_Budget => 5 ms",
            "the unit 'ms' is unknown",
        ),
        // Another kind of value.
        ("Period => \"10 ms\"", "it is a string"),
        ("Period => 1 ms .. 2 ms", "it is a range"),
        ("Period => (10 ms, 20 ms)", "it is a list"),
        ("Period => [a => 1;]", "it is a record"),
        ("Priority => high", "it is a name"),
        ("Priority => 5 ms", "it has the unit 'ms'"),
        ("Priority => 5.5", "it is a real number"),
        ("Code_Size => 1.5 KByte", "it is not a whole number"),
        ("Source_Text => (\"a.c\", 5)", "it is a whole number"),
        ("Scheduling_Protocol => \"RMS\"", "it is a string"),
        (
            "Dispatch_Protocol => Sometimes",
            "'Sometimes' is not one of its names",
        ),
        // A name or a reference that leads nowhere.
        (
            "Period => Nosuch::Tick",
            "gives a constant 'Nosuch::Tick' a value",
        ),
        (
            "Dispatch_Protocol => Nosuch::Kind",
            "gives a constant 'Nosuch::Kind' a value",
        ),
        (
            "Period => compute (Tick)",
            "does not evaluate compute (Tick)",
        ),
        (
            "Actual_Processor_Binding => (reference (nosuch))",
            "there is no 'nosuch' in",
        ),
        // Below zero, or more than spar can count.
        ("Period => -10 ms", "it is negative"),
        ("Priority => -5", "it is out of range"),
        ("Period => 1000000000 hr", "it is too large"),
        // The two parts of a transfer time.
        ("Transmission_Time => 5", "it has no unit"),
        (
            "Transmission_Time => [Fixed => 1 us;]",
            "it has no field 'PerByte'",
        ),
        (
            "Transmission_Time => [Fixed => 1 us; PerByte => 1 ns; Extra => 1 ns;]",
            "it has a field 'Extra'",
        ),
        (
            "Transmission_Time => [Fixed => 1 us; PerByte => 1;]",
            "in its field 'PerByte', it has no unit",
        ),
        // Arithmetic.
        ("Period => 5 ms + 5 ms", "it is arithmetic"),
    ] {
        let found = messages(association);
        assert_eq!(found.len(), 1, "{association}: {found:?}");
        assert!(found[0].contains(reason), "{association}: {}", found[0]);
        let name = association.split_whitespace().next().unwrap();
        assert!(found[0].contains(name), "{association}: {}", found[0]);
    }
}

#[test]
fn what_spar_reads_gives_no_error() {
    for association in [
        "Period => 10 ms",
        "Period => 2.5 ms",
        "Period => 10 MS",
        "Timing_Properties::Period => 10 ms",
        "Compute_Execution_Time => 1 ms .. 2 ms",
        // One value where a range is declared.
        "Compute_Execution_Time => 2 ms",
        // An integer where a real is declared.
        "SEI::GrossWeight => 5 kg",
        "SEI::PowerBudget => 5 mw",
        "Spar_Power::Power_Budget => 5 mW",
        // One element for a list.
        "Source_Text => \"a.c\"",
        "Source_Text => (\"a.c\", \"b.c\")",
        "Dispatch_Protocol => periodic",
        "Scheduling_Protocol => (RMS)",
        "Scheduling_Protocol => My_Own_Protocol",
        "Priority => 5",
        "Priority => 0",
        "Compute_Execution_Time => 0 ms",
        "Compute_Execution_Time => 2 ms .. 2 ms",
        "Compute_Execution_Time => 2000 us .. 3 ms",
        "Code_Size => 10 KByte",
        "Source_Text +=> (\"a.c\")",
        "Dispatch_Protocol => \"Periodic\"",
        "Transmission_Time => 1 ms",
        "Transmission_Time => [fixed => 1 us .. 2 us; PerByte => 1 ns;]",
        "Base_Address => 4096",
        // spar does not know the property, so neither its type.
        "My_Set::Period => \"often\"",
        "Nosuch => 10 msx",
    ] {
        assert_eq!(messages(association), [""; 0], "{association}");
    }
}

/// One wrong value on each kind of element, and each is found where it stands.
#[test]
fn every_kind_of_element_and_every_modal_value_is_checked() {
    let inst = instance(
        "package T\npublic\n\
         thread W\nfeatures\no : out data port { Queue_Size => 1 ms; };\n\
         flows\nf : flow source o;\nend W;\n\
         thread V\nfeatures\ni : in data port;\nflows\nf : flow sink i;\nend V;\n\
         process S\nmodes\nm1 : initial mode;\nm2 : mode;\nend S;\n\
         process implementation S.i\nsubcomponents\nw : thread W;\nv : thread V;\n\
         connections\nc : port w.o -> v.i { Latency => 1 .. 2; };\n\
         flows\ne : end to end flow w.f -> c -> v.f { Latency => 5; };\n\
         properties\n\
         Period => 5 ms in modes (m1), 7 in modes (m2) applies to w;\n\
         Queue_Size => 1 in modes (m1), 2 ms in modes (m2) applies to v.i;\n\
         end S.i;\nend T;\n",
    );
    let found: Vec<_> = check(&inst)
        .into_iter()
        .map(|d| (d.path.join("/"), d.message))
        .collect();
    let paths: Vec<_> = found.iter().map(|(p, _)| p.as_str()).collect();
    assert_eq!(
        paths,
        ["S.i/w", "S.i/w/o", "S.i/v/i", "S.i/c", "S.i/e"],
        "{found:?}"
    );
    assert!(found[0].1.contains("'7' in modes (m2)"), "{}", found[0].1);
}

/// `Deadline => Period` is legal AADL and is followed where that is simple.
#[test]
fn a_value_may_name_another_property_of_its_type() {
    let deadline = |association: &str| {
        let inst = instance(&format!(
            "package T\npublic\nthread W\nproperties\n{association}\nend W;\n\
             process S\nend S;\nprocess implementation S.i\nsubcomponents\nt : thread W;\n\
             end S.i;\nend T;\n"
        ));
        let (t, _) = inst
            .all_components()
            .find(|(_, c)| c.name.as_str() == "t")
            .unwrap();
        let value = inst
            .properties_for(t)
            .get("", "Deadline")
            .map(str::to_string);
        (value.unwrap_or_default(), check(&inst).len())
    };
    let read = |value: &str, errors| (value.to_string(), errors);
    assert_eq!(
        deadline("Period => 9 ms; Deadline => Period;"),
        read("9 ms", 0)
    );
    let by_set = "Period => 9 ms; Deadline => Timing_Properties::Period;";
    assert_eq!(deadline(by_set), read("9 ms", 0));
    // Over two steps.
    let steps = "Period => 9 ms; Deadline => Clock_Period; Clock_Period => Period;";
    assert_eq!(deadline(steps), read("9 ms", 0));
    // No Period: the model gives no value.
    assert_eq!(deadline("Deadline => Period;"), read("Period", 0));
    // Each names the other.
    let ring = "Period => Deadline; Deadline => Period;";
    assert_eq!(deadline(ring), read("Period", 2));
    // The value of the named property cannot be read: both are wrong.
    assert_eq!(deadline("Period => 9; Deadline => Period;"), read("9", 2));
    // Not of the same type, so no property: a priority is no time.
    assert_eq!(
        deadline("Priority => 9; Deadline => Priority;"),
        read("Priority", 1)
    );
}

/// References resolve from where they are written, and may name a component, a
/// feature, a connection, a flow or a mode.
#[test]
fn a_reference_has_to_name_an_element() {
    let of = |path: &str| {
        let inst = instance(&format!(
            "package T\npublic\nthread W\nfeatures\no : out data port;\n\
             flows\ng : flow source o;\nend W;\n\
             thread V\nfeatures\ni : in data port;\nflows\nf : flow sink i;\nend V;\n\
             process S\nmodes\nm1 : initial mode;\nend S;\n\
             process implementation S.i\nsubcomponents\nw : thread W;\nv : thread V;\n\
             connections\nc : port w.o -> v.i;\n\
             flows\ne : end to end flow w.g -> c -> v.f;\nproperties\n\
             Actual_Processor_Binding => (reference ({path})) applies to v;\nend S.i;\nend T;\n"
        ));
        check(&inst).len()
    };
    for path in ["w", "W", "w.o", "w.g", "c", "m1", "e"] {
        assert_eq!(of(path), 0, "{path}");
    }
    for path in ["x", "w.x", "x.o", "o", "w.e"] {
        assert_eq!(of(path), 1, "{path}");
    }
    // spar's own properties are read by name, wherever they are written.
    for (path, errors) in [("t", 0), ("x", 1)] {
        let association = format!("Spar_Migration::Allowed_Targets => (reference ({path}))");
        assert_eq!(messages(&association).len(), errors, "{path}");
    }
}

/// The children of a process inherit its value; the mistake is one mistake.
#[test]
fn an_inherited_value_is_reported_once() {
    let inst = instance(
        "package T\npublic\nthread W\nend W;\nprocess S\nproperties\nPeriod => 10;\nend S;\n\
         process implementation S.i\nsubcomponents\na : thread W;\nb : thread W;\nend S.i;\n\
         end T;\n",
    );
    let paths: Vec<_> = check(&inst).into_iter().map(|d| d.path).collect();
    assert_eq!(paths, [["S.i"]]);
}

/// A type spar does not understand gives no finding, so a new kind of type in
/// the table would leave its properties unchecked without a word.
#[test]
fn only_these_listed_types_are_not_checked() {
    let mut unread: Vec<_> = all_standard_properties()
        .into_iter()
        .filter(|p| Kind::from_type(p.property_set, p.type_description).is_none())
        .map(|p| p.type_description)
        .collect();
    unread.sort();
    unread.dedup();
    // The first is a type nobody reads, the others are classifiers and records.
    assert_eq!(
        unread,
        [
            "aadlinteger units Data_Volume_Units",
            "classifier (abstract implementation)",
            "classifier (subprogram classifier)",
            "list of Connection_Pair",
            "list of Priority_Mapping",
        ]
    );
}

/// The message names the property, the value, the reason and what would be
/// right, and cuts a value that would hide the rest.
#[test]
fn the_message_is_complete_and_short() {
    assert_eq!(
        messages("Period => 10"),
        [
            "property 'Period' has the value '10', which spar cannot read: it has no unit; \
          expected a time with a unit (ps, ns, us, ms, sec, min, hr)"
        ]
    );
    let long = "x".repeat(100);
    let found = messages(&format!("Period => \"{long}\""));
    let shown = format!("'\"{}...'", "x".repeat(79));
    assert!(found[0].contains(&shown), "{}", found[0]);
}

#[test]
fn the_analysis_reports_what_the_check_finds() {
    let inst = instance(
        "package T\npublic\nprocess S\nend S;\nprocess implementation S.i\nproperties\n\
         Period => 10;\nend S.i;\nend T;\n",
    );
    assert_eq!(PropertyValueAnalysis.name(), "property_values");
    let found = PropertyValueAnalysis.analyze(&inst);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].analysis, "property_values");
    assert_eq!(found[0].message, check(&inst)[0].message);
}

/// The types as the table of standard properties writes them.
#[test]
fn each_way_of_writing_a_type_is_read_as_its_kind() {
    let quantity = |q| Some(Kind::Quantity(q));
    let time_range = || Some(Kind::RangeOf(Box::new(Kind::Quantity(Quantity::Time))));
    let whole = |min, max| Some(Kind::Integer { min, max });
    for (set, ty, kind) in [
        ("", "Time", quantity(Quantity::Time)),
        ("", "aadlinteger units Time_Units", quantity(Quantity::Time)),
        ("", "Time_Range", time_range()),
        ("", "range of Time", time_range()),
        ("", "Size", quantity(Quantity::Size)),
        ("", "aadlinteger units Size_Units", quantity(Quantity::Size)),
        (
            "",
            "aadlinteger units Data_Rate_Units",
            quantity(Quantity::Rate),
        ),
        // The network analyses know fewer units, and only their sets say so.
        (
            "Spar_Network",
            "aadlinteger units Data_Rate_Units",
            quantity(Quantity::NetworkRate),
        ),
        ("Spar_Network", "Data_Rate", quantity(Quantity::NetworkRate)),
        ("", "Data_Rate", None),
        ("", "Rate_Spec", Some(Kind::Record)),
        ("", "aadlinteger", whole(0, i64::MAX)),
        ("", "aadlinteger 1..9", whole(1, 9)),
        ("", "aadlinteger 0..2**32", whole(0, 4_294_967_296)),
        ("", "aadlinteger 0..2**32-1", whole(0, 4_294_967_295)),
        ("", "aadlreal", Some(Kind::Real)),
        ("", "aadlboolean", Some(Kind::Boolean)),
        ("", "aadlstring", Some(Kind::Text)),
        (
            "",
            "list of aadlstring",
            Some(Kind::ListOf(Box::new(Kind::Text))),
        ),
    ] {
        assert_eq!(Kind::from_type(set, ty), kind, "{set}::{ty}");
    }
}

/// Properties that analyses read and the table lacks or lists wrongly.
#[test]
fn a_property_outside_the_table_has_its_kind_only_in_its_sets() {
    let of = |q| Some(Kind::Quantity(q));
    for (set, name, kind) in [
        ("", "GrossWeight", of(Quantity::Weight)),
        ("Weight_Properties", "Weight_Limit", of(Quantity::Weight)),
        ("Spar_Power", "Power_Budget", of(Quantity::Power)),
        ("SEI", "Bandwidth", of(Quantity::Rate)),
        (
            "Communication_Properties",
            "Transmission_Time",
            Some(Kind::TransferTime),
        ),
        ("", "Poll_Segment_Time", of(Quantity::Time)),
        (
            "Timing_Properties",
            "Context_Switch_Time",
            of(Quantity::Time),
        ),
        ("SPAR_Properties", "Interrupt_Overhead", of(Quantity::Time)),
        ("Spar_Timing", "Poll_Segment_Time", of(Quantity::Time)),
        ("Memory_Properties", "Memory_Size", of(Quantity::Size)),
        ("AI_ML", "Confidence_Threshold", Some(Kind::Real)),
        ("AI_ML", "OOD_Detection_Enabled", Some(Kind::Boolean)),
        ("AI_ML", "Max_Batch_Size", Some(COUNT)),
        ("AI_ML", "Fallback_Latency", of(Quantity::Time)),
        (
            "AI_ML",
            "Inference_Latency",
            Some(Kind::RangeOf(Box::new(Kind::Quantity(Quantity::Time)))),
        ),
        // The name in another set, and another name in the set.
        ("My_Set", "GrossWeight", None),
        ("My_Set", "Power_Budget", None),
        ("My_Set", "Bandwidth", None),
        ("My_Set", "Transmission_Time", None),
        ("My_Set", "Poll_Segment_Time", None),
        ("My_Set", "Memory_Size", None),
        ("Weight_Properties", "Other", None),
        ("Spar_Power", "Other", None),
        ("Communication_Properties", "Other", None),
        ("Spar_Timing", "Other", None),
        ("Memory_Properties", "Other", None),
    ] {
        assert_eq!(kind_not_listed(set, name), kind, "{set}::{name}");
    }
}

#[test]
fn what_is_expected_is_said_in_words() {
    let q = Kind::Quantity;
    let whole = |min, max| Kind::Integer { min, max };
    let time = "a time with a unit (ps, ns, us, ms, sec, min, hr)";
    for (kind, text) in [
        (q(Quantity::Time), time),
        (
            q(Quantity::Size),
            "a size, a whole number with a unit (bits, Bytes, KByte, MByte, GByte, TByte)",
        ),
        (
            q(Quantity::NetworkRate),
            "a data rate with a unit (bitsps, Bytesps, KBytesps, MBytesps, GBytesps)",
        ),
        (q(Quantity::Weight), "a weight with a unit (kg, g, mg, lb)"),
        (q(Quantity::Power), "a power with a unit (kW, W, mW, uW)"),
        (COUNT, "a whole number from 0, without a unit"),
        (whole(1, 9), "a whole number from 1 to 9, without a unit"),
    ] {
        assert_eq!(kind.expected(), text);
    }
}

/// Expressions that a model text does not lead to, or not for each kind.
#[test]
fn each_form_of_a_value_has_its_answer() {
    use PropertyExpr as E;
    let inst = instance(
        "package T\npublic\nprocess S\nend S;\nprocess implementation S.i\nend S.i;\nend T;\n",
    );
    let (root, _) = inst.all_components().next().unwrap();
    let ms = || Some(Name::new("ms"));
    let time = Kind::Quantity(Quantity::Time);
    let to_nine = Kind::Integer { min: 1, max: 9 };
    let single = Kind::Reference { anywhere: false };
    let nowhere = || E::ReferenceValue("nosuch".into());
    for (kind, expr, reason) in [
        (
            &time,
            E::Opaque("?".into()),
            Some("it is not a property value"),
        ),
        (
            &time,
            E::ValueRef(Name::new("Tick")),
            Some("spar does not look up value (Tick)"),
        ),
        (
            &time,
            E::UnitValue(Box::new(E::Integer(5, None)), Name::new("ms")),
            None,
        ),
        (
            &time,
            E::Real("1.x".into(), ms()),
            Some("spar cannot read its digits"),
        ),
        (&to_nine, E::Integer(0, None), Some("it is out of range")),
        (&to_nine, E::Integer(1, None), None),
        (&to_nine, E::Integer(9, None), None),
        (&to_nine, E::Integer(10, None), Some("it is out of range")),
        (&Kind::Real, E::Integer(1, None), None),
        (&Kind::Real, E::Real("0.5".into(), None), None),
        (
            &Kind::Real,
            E::Real("0.5".into(), ms()),
            Some("it has the unit 'ms'"),
        ),
        (
            &Kind::Real,
            E::Real("-0.5".into(), None),
            Some("it is negative"),
        ),
        (&Kind::Boolean, E::Boolean(false), None),
        (
            &single,
            E::List(vec![nowhere()]),
            Some("there is no 'nosuch' in 'S.i'"),
        ),
    ] {
        let found = problem(&expr, kind, &inst, root);
        assert_eq!(found.as_deref(), reason, "{kind:?} {expr:?}");
    }
}

/// `None` is what lets a command go on, so both answers matter.
#[test]
fn a_command_gets_a_reason_only_for_a_value_nobody_can_read() {
    let model = |period: &str| {
        instance(&format!(
            "package T\npublic\nthread W\nend W;\n\
             process S\nend S;\nprocess implementation S.i\nsubcomponents\n\
             t : thread W {{ Period => {period}; }};\nend S.i;\nend T;\n"
        ))
    };
    assert_eq!(refusal(&model("10 ms")), None);
    let reason = refusal(&model("10")).expect("a value without a unit");
    assert!(reason.starts_with("error: "), "{reason}");
    assert!(reason.contains("it has no unit"), "{reason}");
    assert!(reason.ends_with(" (at S.i/t)\n"), "{reason}");
    assert_eq!(reason.lines().count(), 1, "{reason}");
}
