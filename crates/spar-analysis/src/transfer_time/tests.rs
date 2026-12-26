use super::*;
use spar_hir_def::{GlobalScope, HirDefDatabase, Name, file_item_tree};

fn instance(src: &str) -> SystemInstance {
    let db = HirDefDatabase::default();
    let file = spar_base_db::SourceFile::new(&db, "t.aadl".into(), src.to_string());
    let scope = GlobalScope::from_trees(vec![file_item_tree(&db, file)]);
    let [p, t, i] = ["T", "S", "i"].map(Name::new);
    SystemInstance::instantiate(&scope, &p, &t, &i)
}

/// Two devices, two buses, one of them with a virtual bus in it, and two
/// virtual buses beside them. `bindings` stands in the system.
fn network(bindings: &str) -> SystemInstance {
    instance(&format!(
        "package T\npublic\n\
         data Word\nproperties\nData_Size => 100 Bytes;\nend Word;\n\
         bus B\nend B;\nvirtual bus V\nend V;\n\
         bus implementation B.i\nsubcomponents\nv : virtual bus V;\nend B.i;\n\
         device D\nfeatures\no : out data port Word;\nraw : out data port;\n\
         tick : out event port;\nnet : requires bus access B;\nend D;\n\
         device E\nfeatures\ni : in data port Word;\nraw : in data port;\n\
         tick : in event port;\nend E;\n\
         system S\nfeatures\nall_of_it : out data port Word;\nend S;\n\
         system implementation S.i\nsubcomponents\n\
         b : bus B.i;\nb2 : bus B;\nv1 : virtual bus V;\nv2 : virtual bus V;\n\
         d : device D;\ne : device E;\n\
         connections\n\
         wire : bus access b -> d.net;\n\
         beat : port d.tick -> e.tick;\n\
         word : port d.o -> e.i;\n\
         untyped : port d.raw -> e.raw;\n\
         typed_at_the_end : port d.raw -> e.i;\n\
         to_the_outside : port d.raw -> all_of_it;\n\
         properties\n{bindings}\nend S.i;\nend T;\n"
    ))
}

/// A property section needs an entry.
const NO_BINDING: &str = "Period => 1 ms;";

#[test]
fn the_longest_transfer_is_read_from_a_record_or_a_single_time() {
    let read = |association: &str| {
        let inst = instance(&format!(
            "package T\npublic\nbus B\nend B;\nsystem S\nend S;\n\
             system implementation S.i\nsubcomponents\n\
             b : bus B {{ {association}; }};\nend S.i;\nend T;\n"
        ));
        let (b, _) = inst
            .all_components()
            .find(|(_, c)| c.name.as_str() == "b")
            .unwrap();
        TransferTime::of(inst.properties_for(b)).map(|t| (t.fixed_ps, t.per_byte_ps))
    };
    for (association, expected) in [
        (
            "Transmission_Time => [Fixed => 1 us .. 2 us; PerByte => 3 ns .. 4 ns;]",
            Some((2_000_000, 4_000)),
        ),
        (
            "Transmission_Time => [perbyte => 3 ns; fixed => 2 us;]",
            Some((2_000_000, 3_000)),
        ),
        ("Transmission_Time => 5 us", Some((5_000_000, 0))),
        ("Transmission_Time => 1 us .. 7 us", Some((7_000_000, 0))),
        // Half of a record is not a time.
        ("Transmission_Time => [Fixed => 1 us;]", None),
        ("Transmission_Time => [PerByte => 1 us;]", None),
        ("Period => 5 us", None),
    ] {
        assert_eq!(read(association), expected, "{association}");
    }
}

#[test]
fn a_transfer_takes_the_fixed_time_and_that_of_each_byte() {
    for (fixed_ps, per_byte_ps, bytes, expected) in [
        (100, 7, Some(3), (121, true)),
        (100, 7, Some(0), (100, true)),
        // Without a size only the fixed part is known.
        (100, 7, None, (100, false)),
        (100, 0, None, (100, true)),
        (100, 2, Some(u64::MAX), (u64::MAX, true)),
    ] {
        let time = TransferTime {
            fixed_ps,
            per_byte_ps,
        };
        assert_eq!(time.for_bytes(bytes), expected, "{time:?} {bytes:?}");
    }
}

#[test]
fn a_connection_is_found_by_its_name_unless_it_is_an_access() {
    let inst = network(NO_BINDING);
    let find = |name: &str| {
        let conn = connection_named(&inst, inst.root, name)?;
        Some(inst.connections[conn].name.as_str())
    };
    for (name, expected) in [
        ("beat", Some("beat")),
        ("word", Some("word")),
        ("WORD", Some("word")),
        ("wire", None),
        ("nosuch", None),
    ] {
        assert_eq!(find(name), expected, "{name}");
    }
}

#[test]
fn the_bytes_of_a_transfer_come_from_the_type_at_either_end() {
    let inst = network(NO_BINDING);
    for (name, expected) in [
        ("word", Some(100)),
        ("typed_at_the_end", Some(100)),
        ("to_the_outside", Some(100)),
        ("untyped", None),
        // An event has no data.
        ("beat", Some(0)),
    ] {
        let conn = connection_named(&inst, inst.root, name).unwrap();
        assert_eq!(bytes_of(&inst, conn), expected, "{name}");
    }
}

#[test]
fn a_connection_is_on_what_it_is_bound_to() {
    // Each line is one `Actual_Connection_Binding`.
    let cases: &[(&[&str], &[&str])] = &[
        (&[], &[]),
        (&["(reference (b)) applies to word"], &["b"]),
        (
            &["(reference (b), reference (b2)) applies to word"],
            &["b", "b2"],
        ),
        (&["(reference (b), reference (b)) applies to word"], &["b"]),
        // The binding of the owner is for connections without their own.
        (&["(reference (b))"], &["b"]),
        (
            &["(reference (b))", "(reference (b2)) applies to word"],
            &["b2"],
        ),
    ];
    for &(bindings, expected) in cases {
        let mut text = NO_BINDING.to_string();
        for binding in bindings {
            text += &format!("\nActual_Connection_Binding => {binding};");
        }
        let inst = network(&text);
        let conn = connection_named(&inst, inst.root, "word").unwrap();
        let found = bound_to(&inst, conn).into_iter();
        let found: Vec<_> = found.map(|c| inst.component(c).name.as_str()).collect();
        assert_eq!(found, expected, "{bindings:?}");
    }
}
