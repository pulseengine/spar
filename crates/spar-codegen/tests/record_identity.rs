//! #709 item 1c: a WIT record is named by the classifier it resolves to, not by
//! the text that referenced it. `Vec3.Impl` referenced unqualified and qualified
//! is one record `vec3`, with no package prefix and no `.Impl` suffix, and the
//! Rust side names the same struct `Vec3`. Two different classifiers that would
//! get the same WIT name are refused instead of being merged.

use spar_codegen::{CodegenConfig, CodegenOutput, OutputFormat, generate};
use spar_hir_def::instance::SystemInstance;
use spar_hir_def::name::Name;
use spar_hir_def::resolver::GlobalScope;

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

/// The process and system boilerplate around a `features` block. The thread
/// carries the same ports, because the Rust `types` module collects records
/// from thread ports.
fn wrap(pkg: &str, withs: &str, types: &str, features: &str) -> String {
    wrap_thread(pkg, withs, types, features, features)
}

fn wrap_thread(pkg: &str, withs: &str, types: &str, features: &str, thread: &str) -> String {
    format!(
        "package {pkg}\npublic\n{withs}\n{types}\n
    thread Worker
        features
{thread}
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

const NAV_TYPES: &str = r#"
    data Vec3
    end Vec3;
    data implementation Vec3.Impl
        subcomponents
            x: data Base_Types::Float_32;
            y: data Base_Types::Float_32;
            z: data Base_Types::Float_32;
    end Vec3.Impl;
    data Pose
    end Pose;
    data implementation Pose.Impl
        subcomponents
            pos: data Vec3.Impl;
            vel: data Nav::Vec3.Impl;
    end Pose.Impl;
"#;

fn nav_model() -> String {
    wrap(
        "Nav",
        "  with Base_Types;",
        NAV_TYPES,
        "            a: in data port Vec3.Impl;\n            \
         b: out data port Nav::Vec3.Impl;\n            \
         p: in data port Pose.Impl;",
    )
}

fn count(hay: &str, needle: &str) -> usize {
    hay.matches(needle).count()
}

// rivet: verifies REQ-CODEGEN-WIT-RECORD-NAME-001
#[test]
fn record_is_named_by_its_resolved_classifier() {
    let model = nav_model();
    let out = run(&[("nav.aadl", &model)], "Nav", OutputFormat::Both).expect("codegen succeeds");
    let wit = file(&out, ".wit");

    assert_eq!(count(wit, "record vec3 {"), 1, "one vec3 record:\n{wit}");
    assert_eq!(count(wit, "record pose {"), 1, "one pose record:\n{wit}");
    assert_eq!(count(wit, "record "), 2, "exactly two records:\n{wit}");
    assert!(
        !wit.contains("-impl"),
        "no .Impl suffix in any name:\n{wit}"
    );
    assert!(!wit.contains("nav-vec3"), "no package prefix:\n{wit}");
    for line in [
        "a: func() -> vec3;",
        "set-b: func(val: vec3);",
        "p: func() -> pose;",
        "pos: vec3,",
        "vel: vec3,",
    ] {
        assert!(wit.contains(line), "expected `{line}`:\n{wit}");
    }
    let mut resolve = wit_parser::Resolve::new();
    resolve
        .push_str("nav.wit", wit)
        .unwrap_or_else(|e| panic!("generated WIT does not resolve: {e}\n---\n{wit}"));

    // The Rust types module names the same structs, once each.
    let types = file(&out, "src/types.rs");
    assert_eq!(count(types, "pub struct Vec3 {"), 1, "{types}");
    assert_eq!(count(types, "pub struct Pose {"), 1, "{types}");
    assert!(!types.contains("Impl {"), "no Impl suffix:\n{types}");
}

/// Two packages each declare a `Vec3.Impl`: both would be WIT record `vec3`.
// rivet: verifies REQ-CODEGEN-WIT-RECORD-NAME-001
#[test]
fn two_classifiers_with_one_wit_name_are_refused() {
    let geo_types = r#"
    data Vec3
    end Vec3;
    data implementation Vec3.Impl
        subcomponents
            lat: data Base_Types::Float_64;
            lon: data Base_Types::Float_64;
    end Vec3.Impl;
"#;
    let geo = format!("package Geo\npublic\n  with Base_Types;\n{geo_types}\nend Geo;\n");
    let model = wrap(
        "Nav",
        "  with Base_Types, Geo;",
        NAV_TYPES,
        "            a: in data port Vec3.Impl;\n            \
         g: in data port Geo::Vec3.Impl;",
    );
    for format in [OutputFormat::Wit, OutputFormat::Rust, OutputFormat::Both] {
        let err = run(&[("geo.aadl", &geo), ("nav.aadl", &model)], "Nav", format)
            .expect_err("two classifiers named vec3 must be refused");
        let msg = err.errors.join("\n");
        assert!(
            msg.contains("Nav::Vec3.Impl") && msg.contains("Geo::Vec3.Impl"),
            "{format:?}: error names both classifiers: {msg}"
        );
        assert!(
            msg.contains("`vec3`"),
            "{format:?}: error names the WIT name: {msg}"
        );
    }
}

/// Two implementations of one type in one interface are each named by type and
/// implementation (`vec3-impl`, `vec3-wide`), nested uses included, and the
/// Rust structs follow (owner decision on #709 1c: suffix only when needed).
// rivet: verifies REQ-CODEGEN-WIT-RECORD-NAME-001
#[test]
fn two_implementations_of_one_type_are_named_by_implementation() {
    let wide = r#"
    data implementation Vec3.Wide
        subcomponents
            x: data Base_Types::Float_64;
    end Vec3.Wide;
"#;
    let types = format!("{NAV_TYPES}{wide}");
    let model = wrap(
        "Nav",
        "  with Base_Types;",
        &types,
        "            a: in data port Vec3.Impl;\n            \
         w: in data port Vec3.Wide;\n            \
         p: in data port Pose.Impl;",
    );
    let out = run(&[("nav.aadl", &model)], "Nav", OutputFormat::Both).expect("codegen succeeds");
    let wit = file(&out, ".wit");
    assert_eq!(count(wit, "record vec3-impl {"), 1, "{wit}");
    assert_eq!(count(wit, "record vec3-wide {"), 1, "{wit}");
    assert_eq!(
        count(wit, "record pose {"),
        1,
        "pose keeps its bare name:\n{wit}"
    );
    assert_eq!(count(wit, "record "), 3, "{wit}");
    for line in [
        "a: func() -> vec3-impl;",
        "w: func() -> vec3-wide;",
        "pos: vec3-impl,",
        "vel: vec3-impl,",
    ] {
        assert!(wit.contains(line), "expected `{line}`:\n{wit}");
    }
    let mut resolve = wit_parser::Resolve::new();
    resolve
        .push_str("nav.wit", wit)
        .unwrap_or_else(|e| panic!("generated WIT does not resolve: {e}\n---\n{wit}"));

    let types_rs = file(&out, "src/types.rs");
    assert_eq!(count(types_rs, "pub struct Vec3Impl {"), 1, "{types_rs}");
    assert_eq!(count(types_rs, "pub struct Vec3Wide {"), 1, "{types_rs}");
    assert!(
        types_rs.contains("pub pos: crate::types::Vec3Impl,"),
        "nested field uses the suffixed struct:\n{types_rs}"
    );
    assert!(!types_rs.contains("pub struct Vec3 {"), "{types_rs}");
}

/// Names are decided per process interface: a process that uses one
/// implementation of `Vec3` keeps `vec3` even when another process in the same
/// model uses two.
// rivet: verifies REQ-CODEGEN-WIT-RECORD-NAME-001
#[test]
fn the_suffix_is_decided_per_interface() {
    let model = r#"package Nav
public
  with Base_Types;
    data Vec3
    end Vec3;
    data implementation Vec3.Impl
        subcomponents
            x: data Base_Types::Float_32;
    end Vec3.Impl;
    data implementation Vec3.Wide
        subcomponents
            x: data Base_Types::Float_64;
    end Vec3.Wide;
    process One
        features
            a: in data port Vec3.Impl;
    end One;
    process implementation One.Impl
    end One.Impl;
    process Two
        features
            a: in data port Vec3.Impl;
            w: in data port Vec3.Wide;
    end Two;
    process implementation Two.Impl
    end Two.Impl;
    system Top
    end Top;
    system implementation Top.Impl
        subcomponents
            one: process One.Impl;
            two: process Two.Impl;
    end Top.Impl;
end Nav;
"#;
    let out = run(&[("nav.aadl", model)], "Nav", OutputFormat::Wit).expect("codegen succeeds");
    let wit_of = |process: &str| {
        let header = format!("// Generated from AADL process: Nav::{process}");
        out.files
            .iter()
            .find(|f| f.path.ends_with(".wit") && f.content.starts_with(&header))
            .map(|f| f.content.as_str())
            .unwrap_or_else(|| panic!("no WIT for {process}"))
    };
    let one = wit_of("one");
    let two = wit_of("two");
    assert!(one.contains("record vec3 {"), "One keeps vec3:\n{one}");
    assert!(!one.contains("vec3-impl"), "{one}");
    assert!(
        two.contains("record vec3-impl {") && two.contains("record vec3-wide {"),
        "Two names both implementations:\n{two}"
    );
}

/// A type-and-implementation name can still equal another record's name:
/// `Msg.Left_Turn` and a data type `Msg_Left_Turn` would both be
/// `msg-left-turn`.
// rivet: verifies REQ-CODEGEN-WIT-RECORD-NAME-001
#[test]
fn a_suffixed_name_that_equals_another_record_is_refused() {
    let types = r#"
    data Msg
    end Msg;
    data implementation Msg.Left_Turn
        subcomponents
            a: data Base_Types::Float_32;
    end Msg.Left_Turn;
    data implementation Msg.Right_Turn
        subcomponents
            a: data Base_Types::Float_32;
    end Msg.Right_Turn;
    data Msg_Left_Turn
    end Msg_Left_Turn;
    data implementation Msg_Left_Turn.Impl
        subcomponents
            b: data Base_Types::Float_32;
    end Msg_Left_Turn.Impl;
"#;
    let model = wrap(
        "Nav",
        "  with Base_Types;",
        types,
        "            l: in data port Msg.Left_Turn;\n            \
         r: in data port Msg.Right_Turn;\n            \
         o: in data port Msg_Left_Turn.Impl;",
    );
    let msg = run(&[("nav.aadl", &model)], "Nav", OutputFormat::Wit)
        .expect_err("two records named msg-left-turn must be refused")
        .errors
        .join("\n");
    assert!(
        msg.contains("`Nav::Msg.Left_Turn`, `Nav::Msg_Left_Turn.Impl` would all be WIT record `msg-left-turn`"),
        "{msg}"
    );
}

/// A port typed by the bare type `Vec3` (an opaque alias) and one typed by
/// `Vec3.Impl` (a record) would declare `vec3` twice.
// rivet: verifies REQ-CODEGEN-WIT-RECORD-NAME-001
#[test]
fn a_record_and_an_alias_with_one_wit_name_are_refused() {
    let model = wrap(
        "Nav",
        "  with Base_Types;",
        NAV_TYPES,
        "            a: in data port Vec3.Impl;\n            \
         t: in data port Vec3;",
    );
    let err = run(&[("nav.aadl", &model)], "Nav", OutputFormat::Wit)
        .expect_err("a record and an alias both named vec3 must be refused");
    let msg = err.errors.join("\n");
    assert!(msg.contains("`vec3`"), "error names the WIT name: {msg}");
}

/// The clash is only on thread ports, which only the Rust `types` module reads.
// rivet: verifies REQ-CODEGEN-WIT-RECORD-NAME-001
#[test]
fn a_clash_on_thread_ports_is_refused_for_rust() {
    let geo = "package Geo\npublic\n  with Base_Types;\n
    data Vec3
    end Vec3;
    data implementation Vec3.Impl
        subcomponents
            lat: data Base_Types::Float_64;
    end Vec3.Impl;
end Geo;
";
    let model = wrap_thread(
        "Nav",
        "  with Base_Types, Geo;",
        NAV_TYPES,
        "            a: in data port Vec3.Impl;",
        "            a: in data port Vec3.Impl;\n            \
         g: in data port Geo::Vec3.Impl;",
    );
    let err = run(
        &[("geo.aadl", geo), ("nav.aadl", &model)],
        "Nav",
        OutputFormat::Rust,
    )
    .expect_err("two thread-port classifiers named Vec3 must be refused");
    let msg = err.errors.join("\n");
    assert!(
        msg.contains("Nav::Vec3.Impl") && msg.contains("Geo::Vec3.Impl"),
        "error names both classifiers: {msg}"
    );
}

// rivet: verifies REQ-CODEGEN-WIT-RECORD-NAME-001
#[test]
fn a_refused_field_names_the_record_by_its_classifier() {
    // The WIT name drops the package and implementation, but a refusal must
    // still say which classifier holds the bad field, including a nested one.
    let types = r#"
    data Blob
    end Blob;
    data Inner
    end Inner;
    data implementation Inner.Impl
        subcomponents
            blob: data Blob;
    end Inner.Impl;
    data Outer
    end Outer;
    data implementation Outer.Impl
        subcomponents
            raw: data Blob;
            inner: data Inner.Impl;
    end Outer.Impl;
"#;
    let model = wrap("Nav", "", types, "            o: in data port Outer.Impl;");
    let err = run(&[("nav.aadl", &model)], "Nav", OutputFormat::Wit)
        .expect_err("an opaque field is refused")
        .to_string();
    for needle in [
        "record `Nav::Outer.Impl` field `raw`",
        "record `Nav::Inner.Impl` field `blob`",
    ] {
        assert!(err.contains(needle), "expected `{needle}` in:\n{err}");
    }
}

// rivet: verifies REQ-CODEGEN-WIT-RECORD-NAME-001
#[test]
fn a_clash_error_reads_the_same_whichever_port_comes_first() {
    // The two classifiers are named in sorted order, so the message does not
    // depend on which port declared the record first.
    let geo = "package Geo\npublic\n  with Base_Types;\n    data Vec3\n    end Vec3;\n    \
               data implementation Vec3.Impl\n        subcomponents\n            \
               lat: data Base_Types::Float_64;\n    end Vec3.Impl;\nend Geo;\n";
    let a = "            a: in data port Vec3.Impl;";
    let g = "            g: in data port Geo::Vec3.Impl;";
    let expected = "`Geo::Vec3.Impl`, `Nav::Vec3.Impl` would all be WIT record `vec3`";
    for features in [format!("{a}\n{g}"), format!("{g}\n{a}")] {
        let model = wrap("Nav", "  with Base_Types, Geo;", NAV_TYPES, &features);
        let msg = run(
            &[("geo.aadl", geo), ("nav.aadl", &model)],
            "Nav",
            OutputFormat::Wit,
        )
        .expect_err("two classifiers named vec3 must be refused")
        .errors
        .join("\n");
        assert!(msg.contains(expected), "expected `{expected}` in:\n{msg}");
    }
}

/// Names come from the process interface, not from one thread's ports. The
/// process uses `Msg.A` and `Msg.B`, so both carry the implementation; the
/// thread uses only `Msg.A` and its Rust type must still be `MsgA`, the
/// struct wit-bindgen derives from `msg-a`.
// rivet: verifies REQ-CODEGEN-WIT-RECORD-NAME-001
#[test]
fn a_thread_takes_its_process_interface_names() {
    let model = r#"package Nav
public
  with Base_Types;
    data Msg
    end Msg;
    data implementation Msg.A
        subcomponents
            x: data Base_Types::Unsigned_8;
    end Msg.A;
    data implementation Msg.B
        subcomponents
            y: data Base_Types::Unsigned_16;
    end Msg.B;
    thread Worker
        features
            a: in data port Msg.A;
    end Worker;
    thread implementation Worker.Impl
    end Worker.Impl;
    process Ctrl
        features
            a: in data port Msg.A;
            b: in data port Msg.B;
    end Ctrl;
    process implementation Ctrl.Impl
        subcomponents
            w: thread Worker.Impl;
        connections
            c: port a -> w.a;
    end Ctrl.Impl;
    system Top
    end Top;
    system implementation Top.Impl
        subcomponents
            ctrl: process Ctrl.Impl;
    end Top.Impl;
end Nav;
"#;
    let out = run(&[("nav.aadl", model)], "Nav", OutputFormat::Both).expect("codegen succeeds");
    let wit = file(&out, ".wit");
    assert!(wit.contains("record msg-a {"), "{wit}");
    assert!(wit.contains("record msg-b {"), "{wit}");
    let types = file(&out, "src/types.rs");
    assert!(types.contains("pub struct MsgA {"), "{types}");
    assert!(!types.contains("pub struct Msg {"), "{types}");
    let rust: String = out
        .files
        .iter()
        .filter(|f| f.path.ends_with(".rs"))
        .map(|f| f.content.as_str())
        .collect();
    assert!(rust.contains("crate::types::MsgA"), "{rust}");
    assert!(!rust.contains("crate::types::Msg,"), "{rust}");
    assert!(!rust.contains("crate::types::Msg>"), "{rust}");
}

/// An inter-thread buffer has the type of the connected source port, not of
/// another port on the same thread.
// rivet: verifies REQ-CODEGEN-WIT-RECORD-NAME-001
#[test]
fn an_interthread_buffer_takes_the_source_port_type() {
    let model = r#"package Nav
public
  with Base_Types;
    data Msg
    end Msg;
    data implementation Msg.Impl
        subcomponents
            x: data Base_Types::Unsigned_32;
    end Msg.Impl;
    thread Producer
        features
            pin: in data port Base_Types::Unsigned_8;
            pout: out data port Msg.Impl;
    end Producer;
    thread implementation Producer.Impl
    end Producer.Impl;
    thread Consumer
        features
            cin: in data port Msg.Impl;
    end Consumer;
    thread implementation Consumer.Impl
    end Consumer.Impl;
    process Ctrl
        features
            src: in data port Base_Types::Unsigned_8;
    end Ctrl;
    process implementation Ctrl.Impl
        subcomponents
            p: thread Producer.Impl;
            c: thread Consumer.Impl;
        connections
            k1: port src -> p.pin;
            k2: port p.pout -> c.cin;
    end Ctrl.Impl;
    system Top
    end Top;
    system implementation Top.Impl
        subcomponents
            ctrl: process Ctrl.Impl;
    end Top.Impl;
end Nav;
"#;
    let out = run(&[("nav.aadl", model)], "Nav", OutputFormat::Both).expect("codegen succeeds");
    let lib = out
        .files
        .iter()
        .find(|f| f.content.contains("ITB_P_POUT__C_CIN"))
        .map(|f| f.content.as_str())
        .unwrap_or_else(|| {
            panic!(
                "no inter-thread buffer: {:?}",
                out.files.iter().map(|f| &f.path).collect::<Vec<_>>()
            )
        });
    assert!(
        lib.contains("static ITB_P_POUT__C_CIN: std::cell::RefCell<crate::types::Msg>"),
        "{lib}"
    );
}
