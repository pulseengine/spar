//! REQ-CODEGEN-WIT-EXTENDS-001 (#737): a data type's Data Modeling Annex
//! properties are inherited through `extends`.
//!
//! The standard `Base_Types` declares `data Float_32 extends Float` and puts
//! `Data_Representation => Float` only on `Float`. Up to v0.50.0 the resolver
//! read a type's own `properties` block alone, so `Float_32` lowered to `u32`.

use spar_hir_def::name::{ClassifierRef, Name};
use spar_hir_def::resolver::{DataShape, GlobalScope, ScalarKind};

/// The parts of the standard `Base_Types` this test needs, in its shape:
/// representation on the parent, size and precision on the child.
const MODEL: &str = r#"package P
public
  data Float
    properties
      Data_Model::Data_Representation => Float;
  end Float;
  data Float_32 extends Float
    properties
      Data_Model::IEEE754_Precision => Simple;
      Data_Size => 4 Bytes;
  end Float_32;
  data Float_64 extends Float
    properties
      Data_Size => 8 Bytes;
  end Float_64;
  -- Two levels: representation two parents up, size one up.
  data Sized_Float extends Float
    properties
      Data_Size => 4 Bytes;
  end Sized_Float;
  data Named_Float extends Sized_Float
  end Named_Float;
  data Integer
    properties
      Data_Model::Data_Representation => Integer;
      Data_Model::Number_Representation => Signed;
  end Integer;
  -- The child overrides its parent's Number_Representation and has no size
  -- of its own until the grandchild adds one.
  data Unsigned_Integer extends Integer
    properties
      Data_Model::Number_Representation => Unsigned;
  end Unsigned_Integer;
  data Unsigned_16 extends Unsigned_Integer
    properties
      Data_Size => 2 Bytes;
  end Unsigned_16;
  data Signed_16 extends Integer
    properties
      Data_Size => 2 Bytes;
  end Signed_16;
  -- The child overrides the parent's size.
  data Wide extends Signed_16
    properties
      Data_Size => 4 Bytes;
  end Wide;
  -- The child overrides the parent's Data_Representation.
  data Fixed_16 extends Float
    properties
      Data_Model::Data_Representation => Integer;
      Data_Size => 2 Bytes;
  end Fixed_16;
  -- The last Data_Size counts, and part of a byte takes a whole one. A
  -- property of another set with the same name is another property.
  data Two_Sets
    properties
      Data_Size => 1 Bytes;
      Data_Size => 25 bits;
      My_Set::Data_Size => 2 Bytes;
  end Two_Sets;
  -- An array whose representation, element and dimension sit on the parent.
  data Floats
    properties
      Data_Model::Data_Representation => Array;
      Data_Model::Base_Type => (classifier (Float_32));
      Data_Model::Dimension => (3);
  end Floats;
  data Vec3_Array extends Floats
  end Vec3_Array;
  -- An extends cycle must terminate.
  data Loop_A extends Loop_B
  end Loop_A;
  data Loop_B extends Loop_A
  end Loop_B;
end P;
"#;

fn shape(name: &str) -> DataShape {
    let db = spar_hir_def::HirDefDatabase::default();
    let sf = spar_base_db::SourceFile::new(&db, "p.aadl".to_string(), MODEL.to_string());
    let tree = spar_hir_def::file_item_tree(&db, sf);
    let scope = GlobalScope::from_trees(vec![tree]);
    scope.resolve_data_shape(&Name::new("P"), &ClassifierRef::type_only(Name::new(name)))
}

fn scalar(bytes: u64, kind: ScalarKind) -> DataShape {
    DataShape::Scalar { bytes, kind }
}

// rivet: verifies REQ-CODEGEN-WIT-EXTENDS-001
#[test]
fn float_32_inherits_float_representation() {
    assert_eq!(shape("Float_32"), scalar(4, ScalarKind::Float));
    assert_eq!(shape("Float_64"), scalar(8, ScalarKind::Float));
}

// rivet: verifies REQ-CODEGEN-WIT-EXTENDS-001
#[test]
fn properties_are_inherited_across_two_levels() {
    assert_eq!(shape("Named_Float"), scalar(4, ScalarKind::Float));
    assert_eq!(shape("Unsigned_16"), scalar(2, ScalarKind::Unsigned));
}

// rivet: verifies REQ-CODEGEN-WIT-EXTENDS-001
#[test]
fn the_extending_type_overrides_its_parent() {
    // Unsigned_Integer's Unsigned beats Integer's Signed.
    assert_eq!(shape("Unsigned_16"), scalar(2, ScalarKind::Unsigned));
    // Wide's 4 Bytes beats Signed_16's 2 Bytes; Signed comes from Integer.
    assert_eq!(shape("Wide"), scalar(4, ScalarKind::Signed));
    assert_eq!(shape("Signed_16"), scalar(2, ScalarKind::Signed));
    // Fixed_16's Integer beats Float's Float.
    assert_eq!(shape("Fixed_16"), scalar(2, ScalarKind::Unsigned));
}

#[test]
fn the_last_size_of_the_standard_property_counts() {
    assert_eq!(shape("Two_Sets"), scalar(4, ScalarKind::Unsigned));
}

// rivet: verifies REQ-CODEGEN-WIT-EXTENDS-001
#[test]
fn an_array_inherits_representation_element_and_dimension() {
    assert_eq!(
        shape("Vec3_Array"),
        DataShape::Array {
            element: Box::new(scalar(4, ScalarKind::Float)),
            len: Some(3),
        }
    );
}

/// Negative control: a type with no size anywhere in its chain stays opaque.
// rivet: verifies REQ-CODEGEN-WIT-EXTENDS-001
#[test]
fn an_unsized_chain_stays_opaque() {
    assert_eq!(shape("Float"), DataShape::Opaque);
    assert_eq!(shape("Unsigned_Integer"), DataShape::Opaque);
}

// rivet: verifies REQ-CODEGEN-WIT-EXTENDS-001
#[test]
fn an_extends_cycle_terminates() {
    assert_eq!(shape("Loop_A"), DataShape::Opaque);
}
