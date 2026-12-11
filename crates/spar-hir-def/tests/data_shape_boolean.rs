//! #709 item 1: `Data_Model::Data_Representation => Boolean` resolves to a
//! boolean scalar, so codegen emits `bool` instead of an opaque type.

use spar_hir_def::name::{ClassifierRef, Name};
use spar_hir_def::resolver::{DataShape, GlobalScope, ScalarKind};

const MODEL: &str = r#"package App
public
  with Base_Types;
  data WideFlag
    properties
      Data_Model::Data_Representation => Boolean;
      Data_Size => 4 Bytes;
  end WideFlag;
  data Armed extends Base_Types::Boolean
  end Armed;
  data NotBool extends Base_Types::Boolean
    properties
      Data_Model::Data_Representation => Integer;
      Data_Size => 2 Bytes;
  end NotBool;
end App;
"#;

fn scope() -> GlobalScope {
    let db = spar_hir_def::HirDefDatabase::default();
    let sf = spar_base_db::SourceFile::new(&db, "app.aadl".to_string(), MODEL.to_string());
    GlobalScope::from_trees(vec![spar_hir_def::file_item_tree(&db, sf)])
}

fn cref(pkg: Option<&str>, name: &str) -> ClassifierRef {
    match pkg {
        Some(p) => ClassifierRef::qualified(Name::new(p), Name::new(name)),
        None => ClassifierRef::type_only(Name::new(name)),
    }
}

fn shape(pkg: Option<&str>, name: &str) -> DataShape {
    scope().resolve_data_shape(&Name::new("App"), &cref(pkg, name))
}

fn declared_size(pkg: Option<&str>, name: &str) -> Option<u64> {
    scope().data_size_bytes(&Name::new("App"), &cref(pkg, name))
}

fn boolean(bytes: u64) -> DataShape {
    DataShape::Scalar {
        bytes,
        kind: ScalarKind::Boolean,
    }
}

// rivet: verifies REQ-CODEGEN-WIT-BOOL-001
#[test]
fn the_standard_boolean_is_a_one_byte_boolean() {
    assert_eq!(shape(Some("Base_Types"), "Boolean"), boolean(1));
}

// rivet: verifies REQ-CODEGEN-WIT-BOOL-001
#[test]
fn a_declared_size_is_kept() {
    assert_eq!(shape(None, "WideFlag"), boolean(4));
}

// rivet: verifies REQ-CODEGEN-WIT-BOOL-001
#[test]
fn an_extension_inherits_the_boolean_representation() {
    assert_eq!(shape(None, "Armed"), boolean(1));
}

/// The child's own Data_Representation wins over the parent's Boolean.
// rivet: verifies REQ-CODEGEN-WIT-BOOL-001
#[test]
fn a_child_representation_overrides_boolean() {
    assert_eq!(
        shape(None, "NotBool"),
        DataShape::Scalar {
            bytes: 2,
            kind: ScalarKind::Unsigned
        }
    );
}

/// `data_size_bytes` reports only a size the model declares. The standard
/// Boolean declares none, so it stays `None` even though its shape defaults
/// to one byte.
// rivet: verifies REQ-CODEGEN-WIT-BOOL-001
#[test]
fn data_size_bytes_reports_only_a_declared_size() {
    assert_eq!(declared_size(None, "WideFlag"), Some(4));
    assert_eq!(declared_size(None, "NotBool"), Some(2));
    assert_eq!(declared_size(Some("Base_Types"), "Boolean"), None);
}
