//! #709 item 1d: a data type whose Data Modeling Annex `Data_Representation` is
//! `Enum` becomes a WIT `enum` with one case per `Enumerators` string, kebab-
//! cased, and the Rust side a `crate::types` enum with wit-bindgen's variant
//! names, bridged to the binding's enum case by case.

use spar_codegen::{CodegenConfig, CodegenOutput, OutputFormat, generate};
use spar_hir_def::instance::SystemInstance;
use spar_hir_def::name::Name;
use spar_hir_def::resolver::{DataShape, GlobalScope};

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

fn run(
    files: &[(&str, &str)],
    root_pkg: &str,
    format: OutputFormat,
) -> Result<CodegenOutput, spar_codegen::CodegenError> {
    let (scope, inst) = build(files, root_pkg);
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
        .unwrap_or_else(|| {
            panic!(
                "no generated file ending in {suffix}: {:?}",
                out.files.iter().map(|f| &f.path).collect::<Vec<_>>()
            )
        })
}

fn wit_parses(wit: &str) {
    let mut resolve = wit_parser::Resolve::new();
    resolve
        .push_str("gen.wit", wit)
        .unwrap_or_else(|e| panic!("generated WIT failed to parse: {e}\n---\n{wit}"));
}

/// A process and its thread carrying the same ports, in one package.
fn wrap(pkg: &str, types: &str, features: &str) -> String {
    wrap_conn(pkg, types, features, "")
}

/// [`wrap`] with `connections` in the process implementation, so the
/// thread's ports are marshalled through the process's imported functions.
fn wrap_conn(pkg: &str, types: &str, features: &str, connections: &str) -> String {
    format!(
        "package {pkg}\npublic\n  with Base_Types, Data_Model;\n{types}\n
    thread Worker
        features
{features}
    end Worker;
    thread implementation Worker.Impl
    end Worker.Impl;
    process Ctrl
        features
{features}
    end Ctrl;
    process implementation Ctrl.Impl
        subcomponents
            w: thread Worker.Impl;
{connections}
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

const PILOT: &str = r#"
    data PilotCommand
        properties
            Data_Model::Data_Representation => Enum;
            Data_Model::Enumerators => ("arm", "request_takeoff", "terminate");
    end PilotCommand;
"#;

// rivet: verifies REQ-CODEGEN-WIT-ENUM-001
#[test]
fn enum_port_becomes_a_wit_enum_and_a_rust_enum() {
    let model = wrap_conn(
        "Nav",
        PILOT,
        "            cmd: in data port PilotCommand;",
        "        connections\n            c: port cmd -> w.cmd;",
    );
    let out = run(&[("nav.aadl", &model)], "Nav", OutputFormat::Both).expect("codegen succeeds");
    let wit = file(&out, ".wit");
    assert!(
        wit.contains("    enum pilot-command {\n        arm,\n        request-takeoff,\n        terminate,\n    }\n"),
        "enum with kebab-cased cases in order:\n{wit}"
    );
    assert!(wit.contains("cmd: func() -> pilot-command;"), "{wit}");
    assert!(!wit.contains("list<u8>"), "no opaque fallback:\n{wit}");
    assert!(!wit.contains("type pilot-command"), "no alias:\n{wit}");
    wit_parses(wit);

    let types = file(&out, "src/types.rs");
    assert!(
        types.contains(
            "#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]\npub enum PilotCommand {\n    \
             #[default]\n    Arm,\n    RequestTakeoff,\n    Terminate,\n}\n"
        ),
        "Rust enum with wit-bindgen variant names:\n{types}"
    );
    let lib = out
        .files
        .iter()
        .find(|f| f.path.ends_with("src/lib.rs") && f.content.contains("wit_bindgen::generate!"))
        .map(|f| f.content.as_str())
        .expect("bindings lib.rs");
    assert!(
        lib.contains("PilotCommand> for crate::types::PilotCommand"),
        "binding -> spar bridge:\n{lib}"
    );
    assert!(
        lib.contains("impl From<crate::types::PilotCommand> for "),
        "spar -> binding bridge:\n{lib}"
    );
    for v in ["Arm", "RequestTakeoff", "Terminate"] {
        assert_eq!(
            lib.matches(&format!("::{v} => Self::{v},")).count(),
            2,
            "one arm per direction for {v}:\n{lib}"
        );
    }
    assert!(
        lib.contains("::cmd().into();"),
        "port read converts:\n{lib}"
    );
}

// rivet: verifies REQ-CODEGEN-WIT-ENUM-001
#[test]
fn record_field_of_enum_type_names_the_enum() {
    let types = format!(
        "{PILOT}
    data Frame
    end Frame;
    data implementation Frame.Impl
        subcomponents
            seq: data Base_Types::Unsigned_32;
            cmd: data PilotCommand;
    end Frame.Impl;
"
    );
    let model = wrap_conn(
        "Nav",
        &types,
        "            f: out data port Frame.Impl;",
        "        connections\n            c: port w.f -> f;",
    );
    let out = run(&[("nav.aadl", &model)], "Nav", OutputFormat::Both).expect("codegen succeeds");
    let wit = file(&out, ".wit");
    let enum_at = wit.find("enum pilot-command {").expect("enum declared");
    let record_at = wit.find("record frame {").expect("record declared");
    assert!(
        enum_at < record_at,
        "enum before the record that uses it:\n{wit}"
    );
    assert!(wit.contains("        cmd: pilot-command,\n"), "{wit}");
    assert_eq!(wit.matches("enum pilot-command").count(), 1, "{wit}");
    wit_parses(wit);

    let types_rs = file(&out, "src/types.rs");
    assert!(types_rs.contains("pub enum PilotCommand {"), "{types_rs}");
    assert!(
        types_rs.contains("    pub cmd: crate::types::PilotCommand,\n"),
        "{types_rs}"
    );
    let lib = out
        .files
        .iter()
        .find(|f| f.path.ends_with("src/lib.rs") && f.content.contains("wit_bindgen::generate!"))
        .map(|f| f.content.as_str())
        .expect("bindings lib.rs");
    assert!(
        lib.contains("cmd: v.cmd.into(),"),
        "record field converts:\n{lib}"
    );
    assert!(
        lib.contains("PilotCommand> for crate::types::PilotCommand"),
        "nested enum is bridged:\n{lib}"
    );
}

// rivet: verifies REQ-CODEGEN-WIT-ENUM-001
#[test]
fn the_resolver_reads_enumerators_through_extends_and_ignores_data_size() {
    let src = r#"
package P
public
  with Data_Model;
    data OpMode
        properties
            Data_Model::Data_Representation => Enum;
            Data_Model::Enumerators => ("idle", "armed");
            Data_Size => 1 Bytes;
    end OpMode;
    data OpMode2 extends OpMode
    end OpMode2;
    data Override extends OpMode
        properties
            Data_Model::Enumerators => ("only");
    end Override;
    data NoCases
        properties
            Data_Model::Data_Representation => Enum;
    end NoCases;
end P;
"#;
    let (scope, _) = build(&[("p.aadl", src)], "P");
    let shape = |t: &str| {
        scope.resolve_data_shape(
            &Name::new("P"),
            &spar_hir_def::name::ClassifierRef::qualified(Name::new("P"), Name::new(t)),
        )
    };
    let cases = |s: DataShape| match s {
        DataShape::Enum {
            type_name,
            qualified,
            cases,
        } => (type_name, qualified, cases),
        other => panic!("not an enum: {other:?}"),
    };
    assert_eq!(
        cases(shape("OpMode")),
        (
            "OpMode".into(),
            "P::OpMode".into(),
            vec!["idle".into(), "armed".into()]
        ),
        "a sized enum is an enum, not u8"
    );
    assert_eq!(
        cases(shape("OpMode2")).2,
        vec!["idle".to_string(), "armed".into()]
    );
    assert_eq!(cases(shape("Override")).2, vec!["only".to_string()]);
    assert!(
        matches!(shape("NoCases"), DataShape::Opaque),
        "no enumerators keeps the legacy shape"
    );
}

// rivet: verifies REQ-CODEGEN-WIT-ENUM-001
#[test]
fn enumerators_that_collide_as_wit_cases_are_refused() {
    let types = r#"
    data OpMode
        properties
            Data_Model::Data_Representation => Enum;
            Data_Model::Enumerators => ("Armed", "armed", "idle");
    end OpMode;
"#;
    let model = wrap("Nav", types, "            m: in data port OpMode;");
    for format in [OutputFormat::Wit, OutputFormat::Both] {
        let err = run(&[("nav.aadl", &model)], "Nav", format)
            .expect_err("colliding enumerators are refused");
        let msg = err.errors.join("\n");
        assert!(
            msg.contains(
                "enum `Nav::OpMode`: enumerators `Armed` and `armed` would both be WIT case `armed`"
            ),
            "{msg}"
        );
    }
}

// rivet: verifies REQ-CODEGEN-WIT-ENUM-001
#[test]
fn an_enum_and_a_record_with_one_wit_name_are_refused() {
    let geo = r#"
package Geo
public
  with Data_Model;
    data OpMode
        properties
            Data_Model::Data_Representation => Enum;
            Data_Model::Enumerators => ("idle", "armed");
    end OpMode;
end Geo;
"#;
    let types = r#"
  with Geo;
    data OpMode
    end OpMode;
    data implementation OpMode.Impl
        subcomponents
            raw: data Base_Types::Unsigned_8;
    end OpMode.Impl;
"#;
    let model = wrap(
        "Nav",
        types,
        "            a: in data port Geo::OpMode;\n            b: in data port OpMode.Impl;",
    );
    for format in [OutputFormat::Wit, OutputFormat::Rust, OutputFormat::Both] {
        let err = run(&[("nav.aadl", &model), ("geo.aadl", geo)], "Nav", format)
            .expect_err("one WIT name for an enum and a record is refused");
        let msg = err.errors.join("\n");
        assert!(
            msg.contains("`Geo::OpMode`, `Nav::OpMode.Impl` would all be WIT type `op-mode`"),
            "{msg}"
        );
    }
}

// rivet: verifies REQ-CODEGEN-WIT-ENUM-001
#[test]
fn an_enum_and_a_port_alias_with_one_wit_name_are_refused() {
    let types = format!(
        "{PILOT}
    data Pilot_Command
        properties
            Data_Size => 4 Bytes;
    end Pilot_Command;
"
    );
    let model = wrap(
        "Nav",
        &types,
        "            a: in data port PilotCommand;\n            b: in data port Pilot_Command;",
    );
    let err = run(&[("nav.aadl", &model)], "Nav", OutputFormat::Wit)
        .expect_err("an enum and an alias with one WIT name are refused");
    let msg = err.errors.join("\n");
    assert!(
        msg.contains(
            "port type `Pilot_Command` and enum `Nav::PilotCommand` would both declare WIT type `pilot-command`"
        ),
        "{msg}"
    );
}

// rivet: verifies REQ-CODEGEN-WIT-ENUM-001
#[test]
fn an_enum_reached_twice_is_declared_once_in_rust() {
    // Two ports of the enum type, and two records that each hold a field of
    // it: the types module declares `PilotCommand` once, so it compiles.
    let enum_only = wrap(
        "Nav",
        PILOT,
        "            a: in data port PilotCommand;\n            b: in data port PilotCommand;",
    );
    let out =
        run(&[("nav.aadl", &enum_only)], "Nav", OutputFormat::Rust).expect("codegen succeeds");
    let types_rs = file(&out, "src/types.rs");
    assert_eq!(
        types_rs.matches("pub enum PilotCommand {").count(),
        1,
        "two ports, one enum:\n{types_rs}"
    );
    assert!(
        !types_rs.contains("(no record-typed ports"),
        "a module that declares an enum is not empty:\n{types_rs}"
    );

    let types = format!(
        "{PILOT}
    data A
    end A;
    data implementation A.Impl
        subcomponents
            cmd: data PilotCommand;
    end A.Impl;
    data B
    end B;
    data implementation B.Impl
        subcomponents
            cmd: data PilotCommand;
    end B.Impl;
"
    );
    let records = wrap(
        "Nav",
        &types,
        "            a: in data port A.Impl;\n            b: in data port B.Impl;",
    );
    let out = run(&[("nav.aadl", &records)], "Nav", OutputFormat::Rust).expect("codegen succeeds");
    let types_rs = file(&out, "src/types.rs");
    assert_eq!(
        types_rs.matches("pub enum PilotCommand {").count(),
        1,
        "two record fields, one enum:\n{types_rs}"
    );
}
