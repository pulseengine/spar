//! #709 item 1f: `Wit::Name => "<ident>"` on a data subcomponent names the
//! record field in WIT and in Rust when the AADL name cannot be used. relay's
//! model renames flight-state's `mode` (an AADL reserved word) to
//! `flight_mode` and sets `Wit::Name => "mode"`.

use spar_codegen::{CodegenConfig, CodegenOutput, OutputFormat, generate};
use spar_hir_def::instance::SystemInstance;
use spar_hir_def::name::{ClassifierRef, Name};
use spar_hir_def::resolver::{DataShape, GlobalScope};

fn build(src: &str, root_pkg: &str) -> (GlobalScope, SystemInstance) {
    let db = spar_hir_def::HirDefDatabase::default();
    let sf = spar_base_db::SourceFile::new(&db, "m.aadl".to_string(), src.to_string());
    let scope = GlobalScope::from_trees(vec![spar_hir_def::file_item_tree(&db, sf)]);
    let inst = SystemInstance::instantiate(
        &scope,
        &Name::new(root_pkg),
        &Name::new("Top"),
        &Name::new("Impl"),
    );
    (scope, inst)
}

fn run(src: &str, format: OutputFormat) -> Result<CodegenOutput, spar_codegen::CodegenError> {
    let (scope, inst) = build(src, "Nav");
    let config = CodegenConfig {
        root_name: "top".to_string(),
        output_dir: "out".to_string(),
        format,
        verify: None,
        rivet: false,
        dry_run: true,
    };
    generate(&inst, &scope, &config)
}

fn file<'a>(out: &'a CodegenOutput, suffix: &str) -> &'a str {
    out.files
        .iter()
        .find(|f| f.path.ends_with(suffix))
        .map(|f| f.content.as_str())
        .unwrap_or_else(|| panic!("no generated file ending in {suffix}"))
}

/// One process and thread with an out port of `FlightState.Impl`, whose
/// subcomponents are `fields` and whose properties block is `props`.
fn model(fields: &str, props: &str) -> String {
    format!(
        "package Nav
public
  with Base_Types;
    data FlightState
    end FlightState;
    data implementation FlightState.Impl
        subcomponents
{fields}
{props}
    end FlightState.Impl;
    thread Worker
        features
            s: out data port FlightState.Impl;
    end Worker;
    thread implementation Worker.Impl
    end Worker.Impl;
    process Ctrl
        features
            s: out data port FlightState.Impl;
    end Ctrl;
    process implementation Ctrl.Impl
        subcomponents
            w: thread Worker.Impl;
        connections
            c: port w.s -> s;
    end Ctrl.Impl;
    system Top
    end Top;
    system implementation Top.Impl
        subcomponents
            ctrl: process Ctrl.Impl;
    end Top.Impl;
end Nav;
"
    )
}

// rivet: verifies REQ-CODEGEN-WIT-FIELD-NAME-001
#[test]
fn wit_name_names_the_field_in_wit_rust_and_the_bridge() {
    let src = model(
        "            flight_mode: data Base_Types::Unsigned_8 {Wit::Name => \"mode\";};
            failsafe: data Base_Types::Unsigned_32;
            armed_flag: data Base_Types::Boolean;",
        "        properties
            Wit::Name => \"armed\" applies to armed_flag;",
    );
    let out = run(&src, OutputFormat::Both).expect("codegen succeeds");
    let wit = file(&out, ".wit");
    assert!(
        wit.contains(
            "    record flight-state {\n        mode: u8,\n        failsafe: u32,\n        \
             armed: bool,\n    }\n"
        ),
        "{wit}"
    );
    let mut resolve = wit_parser::Resolve::new();
    resolve
        .push_str("gen.wit", wit)
        .unwrap_or_else(|e| panic!("generated WIT failed to parse: {e}\n{wit}"));

    let types = file(&out, "src/types.rs");
    assert!(types.contains("    pub mode: u8,\n"), "{types}");
    assert!(types.contains("    pub armed: bool,\n"), "{types}");
    assert!(!types.contains("flight_mode"), "{types}");
    let lib = out
        .files
        .iter()
        .find(|f| f.path.ends_with("src/lib.rs") && f.content.contains("wit_bindgen::generate!"))
        .map(|f| f.content.as_str())
        .expect("bindings lib.rs");
    assert_eq!(lib.matches("mode: v.mode,").count(), 2, "{lib}");
    assert_eq!(lib.matches("armed: v.armed,").count(), 2, "{lib}");
}

// rivet: verifies REQ-CODEGEN-WIT-FIELD-NAME-001
#[test]
fn the_resolver_keeps_the_aadl_name_and_reads_wit_name_with_aadl_precedence() {
    let src = model(
        "            a: data Base_Types::Unsigned_8 {Wit::Name => \"own\";};
            b: data Base_Types::Unsigned_8;
            c: data Base_Types::Unsigned_8 {Other_Set::Name => \"x\"; Wit::Optional => false;};
            d: data Base_Types::Unsigned_8 {Wit::Name => \"first\"; Data_Size => 1 Bytes;};",
        "        properties
            Wit::Name => \"by-impl\" applies to a;
            Wit::Name => \"bee\" applies to b;",
    );
    let (scope, _) = build(&src, "Nav");
    let shape = scope.resolve_data_shape(
        &Name::new("Nav"),
        &ClassifierRef::implementation(
            Some(Name::new("Nav")),
            Name::new("FlightState"),
            Name::new("Impl"),
        ),
    );
    let DataShape::Record { fields, .. } = shape else {
        panic!("not a record: {shape:?}");
    };
    let got: Vec<(&str, Option<&str>)> = fields
        .iter()
        .map(|f| (f.name.as_str(), f.wit_name.as_deref()))
        .collect();
    assert_eq!(
        got,
        vec![
            ("a", Some("own")),
            ("b", Some("bee")),
            ("c", None),
            ("d", Some("first")),
        ],
        "the subcomponent's own Wit::Name wins over applies to; another set's \
         Name or another Wit property is not Wit::Name; a later unrelated \
         property does not hide it"
    );
}

// rivet: verifies REQ-CODEGEN-WIT-FIELD-NAME-001
#[test]
fn a_wit_name_that_is_not_a_wit_identifier_is_refused() {
    for bad in ["Mode", "flight_mode", "", "2nd", "a--b", "-a", "a-"] {
        let src = model(
            &format!(
                "            flight_mode: data Base_Types::Unsigned_8 {{Wit::Name => \"{bad}\";}};"
            ),
            "",
        );
        let err = run(&src, OutputFormat::Wit).expect_err(bad);
        let msg = err.errors.join("\n");
        assert!(
            msg.contains(&format!(
                "record `Nav::FlightState.Impl` field `flight_mode`: Wit::Name \"{bad}\" is not a WIT identifier"
            )),
            "{bad}: {msg}"
        );
    }
    for good in ["mode", "a1-b2", "x"] {
        let src = model(
            &format!(
                "            flight_mode: data Base_Types::Unsigned_8 {{Wit::Name => \"{good}\";}};"
            ),
            "",
        );
        run(&src, OutputFormat::Wit).unwrap_or_else(|e| panic!("{good}: {:?}", e.errors));
    }
}

// rivet: verifies REQ-CODEGEN-WIT-FIELD-NAME-001
#[test]
fn two_fields_with_one_wit_name_are_refused() {
    let src = model(
        "            failsafe: data Base_Types::Unsigned_32;
            flight_mode: data Base_Types::Unsigned_8 {Wit::Name => \"failsafe\";};",
        "",
    );
    let err = run(&src, OutputFormat::Wit).expect_err("duplicate WIT field");
    let msg = err.errors.join("\n");
    assert!(
        msg.contains(
            "record `Nav::FlightState.Impl` fields `failsafe` and `flight_mode` would both be WIT field `failsafe`"
        ),
        "{msg}"
    );
}
