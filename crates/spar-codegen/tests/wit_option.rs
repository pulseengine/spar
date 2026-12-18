//! #709 item 1e: a record field whose data subcomponent carries
//! `Wit::Optional => true` becomes a WIT `option<T>` and a Rust `Option<T>`,
//! bridged to the binding inside the `Option`. relay's cascade.wit has five
//! such fields, all in `sensor-frame`.

use spar_codegen::{CodegenConfig, CodegenOutput, OutputFormat, generate};
use spar_hir_def::instance::SystemInstance;
use spar_hir_def::name::{ClassifierRef, Name};
use spar_hir_def::resolver::{DataField, DataShape, GlobalScope, ScalarKind};

fn build(files: &[(&str, &str)], root_pkg: &str) -> (GlobalScope, SystemInstance) {
    let db = spar_hir_def::HirDefDatabase::default();
    let trees = files
        .iter()
        .map(|(name, src)| {
            let sf = spar_base_db::SourceFile::new(&db, name.to_string(), src.to_string());
            spar_hir_def::file_item_tree(&db, sf)
        })
        .collect();
    let scope = GlobalScope::from_trees(trees);
    let inst = SystemInstance::instantiate(
        &scope,
        &Name::new(root_pkg),
        &Name::new("Top"),
        &Name::new("Impl"),
    );
    (scope, inst)
}

fn run(files: &[(&str, &str)], root_pkg: &str) -> CodegenOutput {
    let (scope, inst) = build(files, root_pkg);
    let config = CodegenConfig {
        root_name: "top".to_string(),
        output_dir: "out".to_string(),
        format: OutputFormat::Both,
        verify: None,
        rivet: false,
        dry_run: true,
    };
    generate(&inst, &scope, &config).expect("codegen succeeds")
}

fn file<'a>(out: &'a CodegenOutput, suffix: &str) -> &'a str {
    out.files
        .iter()
        .find(|f| f.path.ends_with(suffix))
        .map(|f| f.content.as_str())
        .unwrap_or_else(|| panic!("no generated file ending in {suffix}"))
}

fn bindings(out: &CodegenOutput) -> &str {
    out.files
        .iter()
        .find(|f| f.path.ends_with("src/lib.rs") && f.content.contains("wit_bindgen::generate!"))
        .map(|f| f.content.as_str())
        .expect("bindings lib.rs")
}

fn wit_parses(wit: &str) {
    let mut resolve = wit_parser::Resolve::new();
    resolve
        .push_str("gen.wit", wit)
        .unwrap_or_else(|e| panic!("generated WIT failed to parse: {e}\n---\n{wit}"));
}

/// A process and its thread with one out port `f` of `Frame.Impl`, connected
/// so the port is marshalled through the process's imported function.
fn model(pkg: &str, types: &str) -> String {
    format!(
        "package {pkg}\npublic\n  with Base_Types, Data_Model;\n{types}\n
    thread Worker
        features
            f: out data port Frame.Impl;
    end Worker;
    thread implementation Worker.Impl
    end Worker.Impl;
    process Ctrl
        features
            f: out data port Frame.Impl;
    end Ctrl;
    process implementation Ctrl.Impl
        subcomponents
            w: thread Worker.Impl;
        connections
            c: port w.f -> f;
    end Ctrl.Impl;
    system Top
    end Top;
    system implementation Top.Impl
        subcomponents
            ctrl: process Ctrl.Impl;
    end Top.Impl;
end {pkg};
"
    )
}

const VEC3: &str = "
    data Vec3
    end Vec3;
    data implementation Vec3.Impl
        subcomponents
            x: data Base_Types::Float_32;
            y: data Base_Types::Float_32;
            z: data Base_Types::Float_32;
    end Vec3.Impl;
    data Phase
        properties
            Data_Model::Data_Representation => Enum;
            Data_Model::Enumerators => (\"hold\", \"land\");
    end Phase;
";

// rivet: verifies REQ-CODEGEN-WIT-OPTION-001
#[test]
fn an_optional_field_is_an_option_in_wit_and_in_rust() {
    let types = format!(
        "{VEC3}
    data Frame
    end Frame;
    data implementation Frame.Impl
        subcomponents
            dt_s: data Base_Types::Float_32;
            heading_rad: data Base_Types::Float_32 {{Wit::Optional => true;}};
            position_ned: data Vec3.Impl {{Wit::Optional => true;}};
            phase: data Phase {{Wit::Optional => true;}};
    end Frame.Impl;
"
    );
    let out = run(&[("nav.aadl", &model("Nav", &types))], "Nav");
    let wit = file(&out, ".wit");
    assert!(
        wit.contains(
            "    record frame {\n        dt-s: f32,\n        heading-rad: option<f32>,\n        \
             position-ned: option<vec3>,\n        phase: option<phase>,\n    }\n"
        ),
        "{wit}"
    );
    let vec3_at = wit.find("record vec3 {").expect("vec3 declared");
    let phase_at = wit.find("enum phase {").expect("phase declared");
    let frame_at = wit.find("record frame {").expect("frame declared");
    assert!(
        vec3_at < frame_at && phase_at < frame_at,
        "inner types first:\n{wit}"
    );
    assert!(!wit.contains("list<u8>"), "{wit}");
    wit_parses(wit);

    let types_rs = file(&out, "src/types.rs");
    assert!(types_rs.contains("    pub dt_s: f32,\n"), "{types_rs}");
    assert!(
        types_rs.contains("    pub heading_rad: Option<f32>,\n"),
        "{types_rs}"
    );
    assert!(
        types_rs.contains("    pub position_ned: Option<crate::types::Vec3>,\n"),
        "{types_rs}"
    );
    assert!(
        types_rs.contains("    pub phase: Option<crate::types::Phase>,\n"),
        "{types_rs}"
    );
    assert!(
        types_rs.contains("pub struct Vec3 {"),
        "nested record defined:\n{types_rs}"
    );
    assert!(
        types_rs.contains("pub enum Phase {"),
        "nested enum defined:\n{types_rs}"
    );

    let lib = bindings(&out);
    assert!(
        lib.contains("heading_rad: v.heading_rad,"),
        "a scalar copies:\n{lib}"
    );
    assert_eq!(
        lib.matches("position_ned: v.position_ned.map(Into::into),")
            .count(),
        2,
        "an optional record converts inside the Option, both ways:\n{lib}"
    );
    assert_eq!(
        lib.matches("phase: v.phase.map(Into::into),").count(),
        2,
        "an optional enum converts inside the Option, both ways:\n{lib}"
    );
    assert!(
        lib.contains("Vec3> for crate::types::Vec3"),
        "Vec3 bridged:\n{lib}"
    );
    assert!(
        lib.contains("Phase> for crate::types::Phase"),
        "Phase bridged:\n{lib}"
    );
}

// rivet: verifies REQ-CODEGEN-WIT-OPTION-001
#[test]
fn only_a_true_wit_optional_on_that_field_makes_it_optional() {
    let types = "
    data Frame
    end Frame;
    data implementation Frame.Impl
        subcomponents
            a: data Base_Types::Float_32;
            b: data Base_Types::Float_32 {Wit::Optional => false;};
            c: data Base_Types::Float_32;
            d: data Base_Types::Float_32;
            e: data Base_Types::Float_32 {Other_Set::Optional => true; Wit::Packed => true;};
            f: data Base_Types::Float_32 {Wit::Optional => true; Data_Size => 4 Bytes;};
        properties
            Wit::Optional => true applies to c;
    end Frame.Impl;
";
    let (scope, _) = build(&[("p.aadl", &model("P", types))], "P");
    let shape = scope.resolve_data_shape(
        &Name::new("P"),
        &ClassifierRef::implementation(Some(Name::new("P")), Name::new("Frame"), Name::new("Impl")),
    );
    let DataShape::Record { fields, .. } = shape else {
        panic!("not a record: {shape:?}");
    };
    let f32_ = DataShape::Scalar {
        bytes: 4,
        kind: ScalarKind::Float,
    };
    let field = |n: &str, shape: DataShape| DataField {
        name: Name::new(n),
        shape,
        wit_name: None,
    };
    assert_eq!(
        fields,
        vec![
            field("a", f32_.clone()),
            field("b", f32_.clone()),
            field("c", DataShape::Option(Box::new(f32_.clone()))),
            field("d", f32_.clone()),
            field("e", f32_.clone()),
            field("f", DataShape::Option(Box::new(f32_))),
        ],
        "`=> false` stays plain, `applies to c` reaches c only, another set's \
         Optional or another Wit property is not Wit::Optional, and a later \
         unrelated property does not hide it"
    );
}

// rivet: verifies REQ-CODEGEN-WIT-OPTION-001
#[test]
fn a_models_own_wit_property_set_still_works() {
    // relay ships a relay-local `property set Wit` until spar has one; it
    // declares four properties, and a model's own set takes precedence.
    let wit_set = "
property set Wit is
  Optional : aadlboolean applies to (data);
  Package : aadlstring applies to (system, process, data, subprogram);
  Interface : aadlstring applies to (data, subprogram, thread, process);
  Name : aadlstring applies to (data, subprogram, feature);
end Wit;
";
    let types = "
    data Frame
    end Frame;
    data implementation Frame.Impl
        subcomponents
            battery_v: data Base_Types::Float_32 {Wit::Optional => true;};
    end Frame.Impl;
";
    let src = model("Nav", types).replace(
        "  with Base_Types, Data_Model;",
        "  with Base_Types, Data_Model, Wit;",
    );
    let out = run(&[("wit.aadl", wit_set), ("nav.aadl", &src)], "Nav");
    let wit = file(&out, ".wit");
    assert!(wit.contains("        battery-v: option<f32>,\n"), "{wit}");
    wit_parses(wit);
}
