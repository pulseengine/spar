//! REQ-AADL-BUILTIN-BASE-TYPES-001 (#709 item 1a): the Data Modeling Annex's
//! standard `Base_Types` package is built in.
//!
//! Up to v0.50.0 a model that said `with Base_Types` without loading a copy
//! of the package got no size for `Base_Types::Float_32`, so codegen refused
//! every such field ("type declares no Data_Size").

use spar_hir_def::name::{ClassifierRef, Name};
use spar_hir_def::resolver::{DataShape, GlobalScope, ScalarKind};

/// A model that uses Base_Types but does not declare it.
const USER: &str = r#"package App
public
  with Base_Types;
  data Speed extends Base_Types::Float_32
  end Speed;
end App;
"#;

/// A model that declares its own Base_Types, with a size the standard
/// package does not give Float_32.
const OWN_BASE_TYPES: &str = r#"package Base_Types
public
  data Float_32
    properties
      Data_Model::Data_Representation => Float;
      Data_Size => 8 Bytes;
  end Float_32;
end Base_Types;
"#;

fn scope(sources: &[(&str, &str)]) -> GlobalScope {
    let db = spar_hir_def::HirDefDatabase::default();
    let trees = sources
        .iter()
        .map(|(path, text)| {
            let sf = spar_base_db::SourceFile::new(&db, path.to_string(), text.to_string());
            spar_hir_def::file_item_tree(&db, sf)
        })
        .collect();
    GlobalScope::from_trees(trees)
}

fn base_type(scope: &GlobalScope, name: &str) -> DataShape {
    scope.resolve_data_shape(
        &Name::new("App"),
        &ClassifierRef::qualified(Name::new("Base_Types"), Name::new(name)),
    )
}

fn scalar(bytes: u64, kind: ScalarKind) -> DataShape {
    DataShape::Scalar { bytes, kind }
}

// rivet: verifies REQ-AADL-BUILTIN-BASE-TYPES-001
#[test]
fn every_sized_standard_type_resolves_without_a_copy() {
    let s = scope(&[("app.aadl", USER)]);
    for (name, bytes) in [
        ("Integer_8", 1),
        ("Integer_16", 2),
        ("Integer_32", 4),
        ("Integer_64", 8),
    ] {
        assert_eq!(
            base_type(&s, name),
            scalar(bytes, ScalarKind::Signed),
            "{name}"
        );
    }
    for (name, bytes) in [
        ("Unsigned_8", 1),
        ("Unsigned_16", 2),
        ("Unsigned_32", 4),
        ("Unsigned_64", 8),
    ] {
        assert_eq!(
            base_type(&s, name),
            scalar(bytes, ScalarKind::Unsigned),
            "{name}"
        );
    }
    assert_eq!(base_type(&s, "Float_32"), scalar(4, ScalarKind::Float));
    assert_eq!(base_type(&s, "Float_64"), scalar(8, ScalarKind::Float));
}

// rivet: verifies REQ-AADL-BUILTIN-BASE-TYPES-001
#[test]
fn a_user_type_extending_a_standard_type_inherits_its_shape() {
    let s = scope(&[("app.aadl", USER)]);
    let shape = s.resolve_data_shape(
        &Name::new("App"),
        &ClassifierRef::type_only(Name::new("Speed")),
    );
    assert_eq!(shape, scalar(4, ScalarKind::Float));
}

/// The standard package gives these no Data_Size, so they stay opaque.
// rivet: verifies REQ-AADL-BUILTIN-BASE-TYPES-001
#[test]
fn the_unsized_standard_types_stay_opaque() {
    let s = scope(&[("app.aadl", USER)]);
    for name in ["Integer", "Natural", "Float", "Character", "String"] {
        assert_eq!(base_type(&s, name), DataShape::Opaque, "{name}");
    }
}

// rivet: verifies REQ-AADL-BUILTIN-BASE-TYPES-001
#[test]
fn a_model_that_declares_base_types_replaces_the_builtin() {
    let s = scope(&[("app.aadl", USER), ("base_types.aadl", OWN_BASE_TYPES)]);
    assert_eq!(base_type(&s, "Float_32"), scalar(8, ScalarKind::Float));
    // The standard package is not loaded beside it, so its other types are
    // not there and the scope reports no duplicate package.
    assert_eq!(base_type(&s, "Unsigned_8"), DataShape::Opaque);
    assert!(s.diagnostics.is_empty(), "{:?}", s.diagnostics);
}

// rivet: verifies REQ-AADL-BUILTIN-BASE-TYPES-001
#[test]
fn the_package_name_match_ignores_case() {
    let lower = OWN_BASE_TYPES.replace("Base_Types", "base_types");
    let s = scope(&[("app.aadl", USER), ("base_types.aadl", &lower)]);
    assert_eq!(base_type(&s, "Float_32"), scalar(8, ScalarKind::Float));
    assert!(s.diagnostics.is_empty(), "{:?}", s.diagnostics);
}

/// The built-in source itself parses and lowers without diagnostics.
// rivet: verifies REQ-AADL-BUILTIN-BASE-TYPES-001
#[test]
fn the_builtin_source_lowers_cleanly() {
    let parse = spar_syntax::parse(spar_hir_def::base_types::SOURCE);
    assert!(parse.errors().is_empty(), "{:?}", parse.errors());
    let tree = spar_hir_def::base_types::item_tree();
    assert_eq!(tree.packages.iter().count(), 1);
    assert!(tree.diagnostics.is_empty(), "{:?}", tree.diagnostics);
}

/// The built-in text is the copy the OSATE first-party baseline covers.
// rivet: verifies REQ-AADL-BUILTIN-BASE-TYPES-001
#[test]
fn the_builtin_source_is_the_oracle_covered_copy() {
    let copy = include_str!("../../../test-data/aadl2rust/base_types.aadl");
    assert_eq!(spar_hir_def::base_types::SOURCE, copy);
}
