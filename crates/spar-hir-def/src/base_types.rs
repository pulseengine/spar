//! The standard `Base_Types` package of the AADL Data Modeling Annex
//! (AS5506/2), built into spar (REQ-AADL-BUILTIN-BASE-TYPES-001, #709 item 1a).
//!
//! A model that says `with Base_Types` resolves `Base_Types::Float_32` and the
//! other sized types without loading its own copy of the package.
//! [`GlobalScope::from_trees`](crate::resolver::GlobalScope::from_trees) adds
//! this package when no loaded file declares one, so a model that declares its
//! own `Base_Types` replaces it.
//!
//! The text is identical to `test-data/aadl2rust/base_types.aadl`, which the
//! first-party OSATE baseline covers; a test in
//! `crates/spar-hir-def/tests/builtin_base_types.rs` keeps the two equal.

use std::sync::{Arc, OnceLock};

use crate::item_tree::ItemTree;

/// The package's name.
pub const NAME: &str = "Base_Types";

/// The package's AADL source.
pub const SOURCE: &str = r#"package Base_Types
public

  with data_model;

  data Boolean
  properties
    Data_Model::Data_Representation => Boolean;
  end Boolean;

  data Integer
  properties
    Data_Model::Data_Representation => Integer;
  end Integer;

  -- Signed integer of various byte sizes

  data Integer_8 extends Integer
  properties
    Data_Model::Number_Representation => Signed;
    Data_Size => 1 Bytes;
  end Integer_8;

  data Integer_16 extends Integer
  properties
    Data_Model::Number_Representation => Signed;
    Data_Size => 2 Bytes;
  end Integer_16;

  data Integer_32 extends Integer
  properties
    Data_Model::Number_Representation => Signed;
    Data_Size => 4 Bytes;
  end Integer_32;

  data Integer_64 extends Integer
  properties
    Data_Model::Number_Representation => Signed;
    Data_Size => 8 Bytes;
  end Integer_64;

  -- Unsigned integer of various byte sizes

  data Unsigned_8 extends Integer
  properties
    Data_Model::Number_Representation => Unsigned;
    Data_Size => 1 Bytes;
  end Unsigned_8;

  data Unsigned_16 extends Integer
  properties
    Data_Model::Number_Representation => Unsigned;
    Data_Size => 2 Bytes;
  end Unsigned_16;

  data Unsigned_32 extends Integer
  properties
    Data_Model::Number_Representation => Unsigned;
    Data_Size => 4 Bytes;
  end Unsigned_32;

  data Unsigned_64 extends Integer
  properties
    Data_Model::Number_Representation => Unsigned;
    Data_Size => 8 Bytes;
  end Unsigned_64;

  data Natural extends Integer
  properties
    Data_Model::Integer_Range => 0 .. Max_Target_Integer;
  end Natural;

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
    Data_Model::IEEE754_Precision => Double;
    Data_Size => 8 Bytes;
  end Float_64;

  data Character
  properties
    Data_Model::Data_Representation => Character;
  end Character;

  data String
  properties
    Data_Model::Data_Representation => String;
  end String;

end Base_Types;
"#;

/// The package lowered to an item tree, once per process.
///
/// Under Miri the tree is empty. Parsing goes through rowan, whose arena
/// trips Miri's borrow checker (rust-analyzer/rowan#192), so every test that
/// parses is already ignored there. Without this, every Miri test that builds
/// a `GlobalScope` would parse this package.
pub fn item_tree() -> Arc<ItemTree> {
    static TREE: OnceLock<Arc<ItemTree>> = OnceLock::new();
    TREE.get_or_init(|| {
        if cfg!(miri) {
            return Arc::new(ItemTree::default());
        }
        let parse = spar_syntax::parse(SOURCE);
        Arc::new(crate::item_tree::lower::lower_file(&parse.syntax_node()))
    })
    .clone()
}
