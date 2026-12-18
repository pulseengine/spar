//! WIT interface definition generation from AADL process instances.
//!
//! For each AADL process component, generates a `.wit` file that describes
//! the process's ports as WIT imports/exports, following the WASI Component
//! Model conventions.

use std::collections::BTreeMap;

use spar_hir_def::instance::{ComponentInstanceIdx, SystemInstance};
use spar_hir_def::item_tree::{ComponentCategory, Direction, FeatureKind};
use spar_hir_def::name::ClassifierRef;
use spar_hir_def::resolver::{DataField, DataShape, GlobalScope, ScalarKind};

use crate::GeneratedFile;

/// Default WIT representation for an AADL data type with no further detail.
/// A byte buffer is always valid and bindable; `bytes` is NOT a WIT primitive.
const DEFAULT_WIT_TYPE: &str = "list<u8>";

/// The WIT scalar for a power-of-two `Data_Size` in bytes and its numeric
/// representation, or `None` if not directly representable — which would force a
/// heap-allocating `list<u8>` at the ABI boundary (a no_alloc violation). WIT
/// has no f8/f16, so sub-32-bit floats are unrepresentable.
/// REQ-CODEGEN-WIT-RECORDS-001 (#319).
fn scalar_wit(bytes: u64, kind: ScalarKind) -> Option<&'static str> {
    match kind {
        ScalarKind::Float => match bytes {
            4 => Some("f32"),
            8 => Some("f64"),
            _ => None,
        },
        ScalarKind::Signed => match bytes {
            1 => Some("s8"),
            2 => Some("s16"),
            4 => Some("s32"),
            8 => Some("s64"),
            _ => None,
        },
        ScalarKind::Unsigned => match bytes {
            1 => Some("u8"),
            2 => Some("u16"),
            4 => Some("u32"),
            8 => Some("u64"),
            _ => None,
        },
        ScalarKind::Boolean => Some("bool"),
    }
}

/// One emitted WIT type definition, in dependency order.
enum TypeDef {
    /// `record name { field: type, ... }`.
    Record(String, Vec<(String, String)>),
    /// `enum name { case, ... }` (#709 item 1d).
    Enum(String, Vec<String>),
}
type RecordDef = TypeDef;

/// Declare a WIT `enum` for an Enum data type once and return its WIT name.
/// Two enumerators that kebab-case to one WIT case are refused, naming the
/// data type by classifier. #709 item 1d.
fn declare_enum(
    type_name: &str,
    qualified: &str,
    cases: &[String],
    out: &mut Vec<RecordDef>,
    seen: &mut std::collections::BTreeSet<String>,
    errors: &mut Vec<String>,
) -> String {
    let wit_name = wit_ident(type_name);
    if !seen.insert(wit_name.clone()) {
        return wit_name;
    }
    let mut by_case: BTreeMap<String, &str> = BTreeMap::new();
    let mut wit_cases = Vec::with_capacity(cases.len());
    for case in cases {
        let w = wit_ident(case);
        if let Some(first) = by_case.insert(w.clone(), case) {
            errors.push(format!(
                "enum `{qualified}`: enumerators `{first}` and `{case}` would both be WIT case `{w}`"
            ));
            continue;
        }
        wit_cases.push(w);
    }
    out.push(TypeDef::Enum(wit_name.clone(), wit_cases));
    wit_name
}

/// Resolve a [`DataShape`] to the WIT type string used to reference it (a scalar
/// keyword, a nested record name, or a `list<T[, N]>`), emitting any nested
/// record definitions into `out` along the way. A non-encodable scalar/opaque
/// leaf is collected into `errors` (the no_alloc hard-error policy) and a `u8`
/// placeholder returned — the caller aborts on any error before emitting.
/// REQ-CODEGEN-WIT-ARRAY-001 (#345) extends this to array elements.
fn shape_wit_type(
    shape: &DataShape,
    out: &mut Vec<RecordDef>,
    seen: &mut std::collections::BTreeSet<String>,
    errors: &mut Vec<String>,
) -> String {
    match shape {
        DataShape::Scalar { bytes, kind } => match scalar_wit(*bytes, *kind) {
            Some(w) => w.to_string(),
            None => {
                errors.push(format!(
                    "{bytes}-byte {kind:?} has no no_alloc WIT scalar (int 1/2/4/8, float 4/8 only)"
                ));
                "u8".to_string()
            }
        },
        DataShape::Record {
            type_name,
            qualified,
            fields,
        } => flatten_record(type_name, qualified, fields, out, seen, errors),
        DataShape::Enum {
            type_name,
            qualified,
            cases,
        } => declare_enum(type_name, qualified, cases, out, seen, errors),
        DataShape::Array { element, len } => {
            let elem = shape_wit_type(element, out, seen, errors);
            match len {
                Some(n) => format!("list<{elem}, {n}>"),
                None => format!("list<{elem}>"),
            }
        }
        DataShape::Option(inner) => {
            format!("option<{}>", shape_wit_type(inner, out, seen, errors))
        }
        DataShape::Opaque => {
            errors.push(
                "array element type declares no Data_Size and has no fields — it cannot be \
                 encoded without heap allocation"
                    .to_string(),
            );
            "u8".to_string()
        }
    }
}

/// Recursively flatten a `Record` shape into WIT record definitions, appending
/// each distinct record to `out` in NESTED-FIRST order (a record is pushed after
/// the records it depends on) and returning the top record's WIT type name.
/// A nested-record field becomes a reference to that record's type; a genuinely
/// non-encodable field (non-power-of-two `Data_Size`, sub-32-bit float, or an
/// opaque type) is collected into `errors` — the caller refuses to generate
/// (the user-chosen no_alloc hard-error policy). REQ-CODEGEN-WIT-RECORDS-001 (#319).
fn flatten_record(
    type_name: &str,
    qualified: &str,
    fields: &[DataField],
    out: &mut Vec<RecordDef>,
    seen: &mut std::collections::BTreeSet<String>,
    errors: &mut Vec<String>,
) -> String {
    let wit_name = wit_ident(type_name);
    if !seen.insert(wit_name.clone()) {
        return wit_name; // already flattened (shared nested type)
    }
    let mut rows = Vec::with_capacity(fields.len());
    // WIT field name -> the AADL field that took it (#709 item 1f).
    let mut taken: BTreeMap<String, &str> = BTreeMap::new();
    for f in fields {
        let field = f.field_name();
        if let Some(name) = &f.wit_name
            && !is_kebab_ident(name)
        {
            errors.push(format!(
                "record `{qualified}` field `{}`: Wit::Name \"{name}\" is not a WIT \
                 identifier (lowercase words of letters and digits joined by `-`, \
                 each starting with a letter)",
                f.name
            ));
            continue;
        }
        if let Some(first) = taken.insert(wit_ident(field), f.name.as_str()) {
            errors.push(format!(
                "record `{qualified}` fields `{first}` and `{}` would both be WIT field `{}`",
                f.name,
                wit_ident(field)
            ));
            continue;
        }
        match &f.shape {
            DataShape::Scalar { bytes, kind } => match scalar_wit(*bytes, *kind) {
                Some(w) => rows.push((wit_ident(field), w.to_string())),
                None => errors.push(format!(
                    "record `{qualified}` field `{field}`: {bytes}-byte {kind:?} has no \
                     no_alloc WIT scalar (int 1/2/4/8, float 4/8 only)"
                )),
            },
            DataShape::Record {
                type_name: nested_tn,
                qualified: nested_q,
                fields: nested_fields,
            } => {
                let nested = flatten_record(nested_tn, nested_q, nested_fields, out, seen, errors);
                rows.push((wit_ident(field), nested));
            }
            DataShape::Array { .. } | DataShape::Enum { .. } | DataShape::Option(_) => {
                let wit_ty = shape_wit_type(&f.shape, out, seen, errors);
                rows.push((wit_ident(field), wit_ty));
            }
            DataShape::Opaque => errors.push(format!(
                "record `{qualified}` field `{field}`: type declares no Data_Size and has no \
                 fields — it cannot be encoded without heap allocation"
            )),
        }
    }
    // Pushed AFTER its nested records (post-order), so definitions are emitted
    // dependency-first.
    out.push(TypeDef::Record(wit_name.clone(), rows));
    wit_name
}

/// Whether `s` is a plain WIT identifier: lowercase words of ASCII letters
/// and digits joined by single `-`, each word starting with a letter. A
/// `Wit::Name` override must be one, so the WIT field and the Rust field
/// wit-bindgen derives from it are both exactly what the model says.
fn is_kebab_ident(s: &str) -> bool {
    !s.is_empty()
        && s.split('-').all(|w| {
            w.starts_with(|c: char| c.is_ascii_lowercase())
                && w.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        })
}

/// The WIT name of every record one process's interface uses (#709 item 1c),
/// keyed by the record's qualified classifier (`Pkg::Type.Impl`). The value
/// is the text the generators turn into names: [`wit_ident`] for WIT and
/// `rust_gen::bindgen_name` for the Rust type, which is the name wit-bindgen
/// derives from that WIT name.
///
/// A record is named by its data type alone (`vec3` for `Nav::Vec3.Impl`).
/// When the interface uses several implementations of one data type, each is
/// named by type and implementation (`msg-left-turn`, `msg-right-turn`), so
/// adding a second implementation renames the first.
#[derive(Debug, Default)]
pub(crate) struct RecordNames(BTreeMap<String, String>);

impl RecordNames {
    /// `shape` with every record, nested ones included, renamed to its
    /// interface name. A record this map does not know keeps its name.
    pub(crate) fn apply(&self, shape: DataShape) -> DataShape {
        match shape {
            DataShape::Record {
                type_name,
                qualified,
                fields,
            } => DataShape::Record {
                type_name: self.0.get(&qualified).cloned().unwrap_or(type_name),
                fields: fields
                    .into_iter()
                    .map(|f| DataField {
                        name: f.name,
                        shape: self.apply(f.shape),
                        wit_name: f.wit_name,
                    })
                    .collect(),
                qualified,
            },
            DataShape::Enum {
                type_name,
                qualified,
                cases,
            } => DataShape::Enum {
                type_name: self.0.get(&qualified).cloned().unwrap_or(type_name),
                qualified,
                cases,
            },
            DataShape::Array { element, len } => DataShape::Array {
                element: Box::new(self.apply(*element)),
                len,
            },
            DataShape::Option(inner) => DataShape::Option(Box::new(self.apply(*inner))),
            other => other,
        }
    }
}

/// Name the records of a process's interface, or refuse the process when a
/// WIT name would be declared twice (#709 item 1c). The records are those of
/// the process's ports and of its child threads' ports, because the Rust
/// `types` module collects them from thread ports; this runs for
/// `--format rust` as well, since the Rust structs carry the same names.
///
/// Refused: one data type name declared in two packages (`Geo::Vec3` and
/// `Nav::Vec3`); a type-and-implementation name that equals another record's
/// name; a record name that equals the alias a port typed by a bare data type
/// declares. Merging any of them would give one the other's fields.
pub(crate) fn record_names(
    inst: &SystemInstance,
    scope: &GlobalScope,
    proc_idx: ComponentInstanceIdx,
) -> Result<RecordNames, crate::CodegenError> {
    let comp = inst.component(proc_idx);
    // qualified -> data type name, for every record reachable from a port.
    let mut found: BTreeMap<String, String> = BTreeMap::new();
    // The qualified names in `found` that are enums, not records (#709 1d).
    let mut enums: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut aliases: BTreeMap<String, String> = BTreeMap::new();
    for &fi in &comp.features {
        let Some(cref) = inst.features[fi].classifier.as_ref() else {
            continue;
        };
        let shape = scope.resolve_data_shape(&comp.package, cref);
        if !matches!(shape, DataShape::Record { .. } | DataShape::Enum { .. }) {
            aliases.insert(wit_ident(&cref.to_string()), cref.to_string());
        }
        collect_records(&shape, &mut found, &mut enums);
    }
    for &child_idx in &comp.children {
        let child = inst.component(child_idx);
        if child.category != ComponentCategory::Thread {
            continue;
        }
        for &fi in &child.features {
            if let Some(cref) = inst.features[fi].classifier.as_ref() {
                collect_records(
                    &scope.resolve_data_shape(&child.package, cref),
                    &mut found,
                    &mut enums,
                );
            }
        }
    }

    let mut errors: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    // Group by the WIT name of the data type. BTreeMap order keeps every
    // message independent of port order.
    let mut by_type: BTreeMap<String, Vec<(&String, &String)>> = BTreeMap::new();
    for (qualified, type_name) in &found {
        by_type
            .entry(wit_ident(type_name))
            .or_default()
            .push((qualified, type_name));
    }
    let mut names = RecordNames::default();
    for (wit_name, members) in &by_type {
        if let [(qualified, type_name)] = members.as_slice() {
            names.0.insert((*qualified).clone(), (*type_name).clone());
            continue;
        }
        // An enum has no implementation to tell it apart by, so a WIT name an
        // enum shares with any other type is refused.
        if members.iter().any(|(q, _)| enums.contains(*q)) {
            let list: Vec<String> = members.iter().map(|(q, _)| format!("`{q}`")).collect();
            errors.insert(format!(
                "{} would all be WIT type `{wit_name}`: rename one of the data types",
                list.join(", ")
            ));
            continue;
        }
        let packages: std::collections::BTreeSet<&str> = members
            .iter()
            .map(|(q, t)| split_qualified(q, t).0)
            .collect();
        if packages.len() > 1 {
            let list: Vec<String> = members.iter().map(|(q, _)| format!("`{q}`")).collect();
            errors.insert(format!(
                "{} would all be WIT record `{wit_name}`: a record is named without its \
                 package, so rename the data type in one of the packages",
                list.join(", ")
            ));
            continue;
        }
        for (qualified, type_name) in members {
            let implementation = split_qualified(qualified, type_name).1;
            names.0.insert(
                (*qualified).clone(),
                format!("{type_name}.{implementation}"),
            );
        }
    }

    // A type-and-implementation name can still equal another record's name
    // (`Msg.Left_Turn` and a data type `Msg_Left_Turn`).
    let mut by_name: BTreeMap<String, Vec<&String>> = BTreeMap::new();
    for (qualified, name) in &names.0 {
        by_name.entry(wit_ident(name)).or_default().push(qualified);
    }
    for (wit_name, claimants) in &by_name {
        if claimants.len() > 1 {
            let list: Vec<String> = claimants.iter().map(|q| format!("`{q}`")).collect();
            let kind = if claimants.iter().any(|q| enums.contains(*q)) {
                "type"
            } else {
                "record"
            };
            errors.insert(format!(
                "{} would all be WIT {kind} `{wit_name}`: rename one of the data types",
                list.join(", ")
            ));
        }
    }
    for (name, classifier) in &aliases {
        if let Some(claimants) = by_name.get(name) {
            let kind = if enums.contains(claimants[0]) {
                "enum"
            } else {
                "record"
            };
            errors.insert(format!(
                "port type `{classifier}` and {kind} `{}` would both declare WIT type `{name}`",
                claimants[0]
            ));
        }
    }
    if errors.is_empty() {
        Ok(names)
    } else {
        Err(crate::CodegenError {
            errors: errors.into_iter().collect(),
        })
    }
}

/// Every record and enum in `shape`, nested ones included, as qualified ->
/// type name; the enums' qualified names also go into `enums`.
fn collect_records(
    shape: &DataShape,
    found: &mut BTreeMap<String, String>,
    enums: &mut std::collections::BTreeSet<String>,
) {
    match shape {
        DataShape::Record {
            type_name,
            qualified,
            fields,
        } => {
            if found.insert(qualified.clone(), type_name.clone()).is_none() {
                for f in fields {
                    collect_records(&f.shape, found, enums);
                }
            }
        }
        DataShape::Enum {
            type_name,
            qualified,
            ..
        } => {
            found.insert(qualified.clone(), type_name.clone());
            enums.insert(qualified.clone());
        }
        DataShape::Array { element, .. } | DataShape::Option(element) => {
            collect_records(element, found, enums)
        }
        DataShape::Scalar { .. } | DataShape::Opaque => {}
    }
}

/// Split `Pkg::Type.Impl` into (`Pkg`, `Impl`), given the type name. The
/// resolver builds `qualified` as `{package}::{type}.{impl}`, and a package
/// name may itself contain `::`.
fn split_qualified<'a>(qualified: &'a str, type_name: &str) -> (&'a str, &'a str) {
    let (package, rest) = qualified.rsplit_once("::").unwrap_or(("", qualified));
    let implementation = rest
        .get(type_name.len()..)
        .and_then(|r| r.strip_prefix('.'))
        .unwrap_or(rest);
    (package, implementation)
}

/// Resolve `cref` as component `comp_idx` sees it, with its records named as
/// the enclosing process's interface names them. A component outside any
/// process, or a process whose names are refused (generation stops on that
/// error before any caller here runs), keeps the resolver's names.
pub(crate) fn named_shape(
    inst: &SystemInstance,
    scope: &GlobalScope,
    comp_idx: ComponentInstanceIdx,
    cref: &ClassifierRef,
) -> DataShape {
    let comp = inst.component(comp_idx);
    let shape = scope.resolve_data_shape(&comp.package, cref);
    let mut at = Some(comp_idx);
    while let Some(idx) = at {
        let c = inst.component(idx);
        if c.category == ComponentCategory::Process {
            return match record_names(inst, scope, idx) {
                Ok(names) => names.apply(shape),
                Err(_) => shape,
            };
        }
        at = c.parent;
    }
    shape
}

/// Generate a WIT file for a process instance.
///
/// Identifiers are emitted in WIT kebab-case (see [`wit_ident`]) — NOT the
/// Rust `snake_case` used elsewhere in codegen — and every named data type a
/// port references is emitted as a `type` alias so the interface resolves
/// under `wasm-tools` / `wit-bindgen` (see issue #254).
pub fn generate_wit(
    inst: &SystemInstance,
    scope: &GlobalScope,
    proc_idx: ComponentInstanceIdx,
) -> Result<GeneratedFile, crate::CodegenError> {
    let names = record_names(inst, scope, proc_idx)?;
    let comp = inst.component(proc_idx);
    // By instance path when another process shares this name (#543).
    let name = crate::naming::process_names(inst, proc_idx).wit_name;
    let pkg_name = wit_ident(comp.package.as_str());

    let mut wit = String::new();
    wit.push_str(&format!(
        "// Generated from AADL process: {}::{}\n",
        comp.package, comp.name
    ));
    wit.push_str(&format!("package {pkg_name}:{name};\n\n"));

    // Collect child threads to generate interfaces
    let child_threads: Vec<_> = comp
        .children
        .iter()
        .filter(|&&child_idx| inst.component(child_idx).category == ComponentCategory::Thread)
        .collect();

    // First pass: collect every named data type a port references, keyed by its
    // WIT identifier, remembering the classifier so we can resolve its shape.
    // WIT rejects references to undefined types, so every referenced type must
    // be emitted (as a scalar alias, a record, or a byte-buffer fallback).
    let mut referenced: BTreeMap<String, ClassifierRef> = BTreeMap::new();
    for &fi in &comp.features {
        let feat = &inst.features[fi];
        if let Some(cref) = feat.classifier.as_ref() {
            referenced
                .entry(wit_ident(&cref.to_string()))
                .or_insert_with(|| cref.clone());
        }
    }

    // Generate an interface for the process's own ports.
    wit.push_str(&format!("interface {name}-ports {{\n"));

    // Resolve each referenced data type to its shape and emit it. A
    // `data implementation` with scalar subcomponents becomes a WIT `record`
    // (REQ-CODEGEN-WIT-RECORDS-001, #319) instead of an opaque `list<u8>` blob
    // that would force `cabi_realloc` at the ABI boundary. Scalar-sized data
    // types map to precise WIT integers (1 -> u8 ... 8 -> u64).
    let mut record_defs: Vec<RecordDef> = Vec::new();
    let mut seen: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut aliases: Vec<(String, String)> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    // The WIT type each port names: a record's own name (#709 item 1c), or
    // the alias keyed by the reference text.
    let mut port_types: BTreeMap<String, String> = BTreeMap::new();
    for (ty, cref) in &referenced {
        match names.apply(scope.resolve_data_shape(&comp.package, cref)) {
            // A record (and its nested records, transitively) — refuse on any
            // non-encodable field.
            DataShape::Record {
                type_name,
                qualified,
                fields,
            } => {
                port_types.insert(ty.clone(), wit_ident(&type_name));
                flatten_record(
                    &type_name,
                    &qualified,
                    &fields,
                    &mut record_defs,
                    &mut seen,
                    &mut errors,
                );
            }
            DataShape::Enum {
                type_name,
                qualified,
                cases,
            } => {
                let wit_name = declare_enum(
                    &type_name,
                    &qualified,
                    &cases,
                    &mut record_defs,
                    &mut seen,
                    &mut errors,
                );
                port_types.insert(ty.clone(), wit_name);
            }
            DataShape::Scalar { bytes, kind } => {
                let wit_ty = scalar_wit(bytes, kind).unwrap_or(DEFAULT_WIT_TYPE);
                aliases.push((ty.clone(), wit_ty.to_string()));
            }
            // An Array data type aliases to a `list<T[, N]>` (fixed-size when the
            // Dimension is known — bounded, no `cabi_realloc`). Any nested record
            // element is emitted into `record_defs` first. #345.
            shape @ (DataShape::Array { .. } | DataShape::Option(_)) => {
                let wit_ty = shape_wit_type(&shape, &mut record_defs, &mut seen, &mut errors);
                aliases.push((ty.clone(), wit_ty));
            }
            DataShape::Opaque => aliases.push((ty.clone(), DEFAULT_WIT_TYPE.to_string())),
        }
    }
    for (alias, _) in &aliases {
        port_types.insert(alias.clone(), alias.clone());
    }
    if !errors.is_empty() {
        return Err(crate::CodegenError { errors });
    }
    // Emit record definitions dependency-first (nested before outer), then the
    // scalar / byte-buffer aliases.
    for def in &record_defs {
        match def {
            TypeDef::Record(rec_name, rows) => {
                wit.push_str(&format!("    record {rec_name} {{\n"));
                for (fname, fty) in rows {
                    wit.push_str(&format!("        {fname}: {fty},\n"));
                }
            }
            TypeDef::Enum(enum_name, cases) => {
                wit.push_str(&format!("    enum {enum_name} {{\n"));
                for case in cases {
                    wit.push_str(&format!("        {case},\n"));
                }
            }
        }
        wit.push_str("    }\n");
    }
    for (alias, wit_ty) in &aliases {
        wit.push_str(&format!("    type {alias} = {wit_ty};\n"));
    }
    if !referenced.is_empty() {
        wit.push('\n');
    }

    for &fi in &comp.features {
        let feat = &inst.features[fi];
        let feat_name = wit_ident(feat.name.as_str());
        let type_name = feat
            .classifier
            .as_ref()
            .map(|c| {
                let key = wit_ident(&c.to_string());
                port_types.get(&key).cloned().unwrap_or(key)
            })
            .unwrap_or_else(|| DEFAULT_WIT_TYPE.to_string());

        match feat.kind {
            FeatureKind::DataPort => {
                let dir = feat.direction.unwrap_or(Direction::In);
                match dir {
                    Direction::In => {
                        wit.push_str(&format!("    {feat_name}: func() -> {type_name};\n"));
                    }
                    Direction::Out => {
                        wit.push_str(&format!("    set-{feat_name}: func(val: {type_name});\n"));
                    }
                    Direction::InOut => {
                        wit.push_str(&format!("    {feat_name}: func() -> {type_name};\n"));
                        wit.push_str(&format!("    set-{feat_name}: func(val: {type_name});\n"));
                    }
                }
            }
            FeatureKind::EventPort => {
                wit.push_str(&format!("    {feat_name}: func();\n"));
            }
            FeatureKind::EventDataPort => {
                let dir = feat.direction.unwrap_or(Direction::In);
                match dir {
                    Direction::In => {
                        wit.push_str(&format!(
                            "    on-{feat_name}: func() -> option<{type_name}>;\n"
                        ));
                    }
                    Direction::Out => {
                        wit.push_str(&format!("    emit-{feat_name}: func(val: {type_name});\n"));
                    }
                    Direction::InOut => {
                        wit.push_str(&format!(
                            "    on-{feat_name}: func() -> option<{type_name}>;\n"
                        ));
                        wit.push_str(&format!("    emit-{feat_name}: func(val: {type_name});\n"));
                    }
                }
            }
            _ => {
                wit.push_str(&format!("    // unsupported feature kind: {feat_name}\n"));
            }
        }
    }

    wit.push_str("}\n\n");

    // Generate world. Each child thread exports the lifecycle entry points its
    // `Dispatch_Protocol` implies (REQ-CODEGEN-WIT-RECORDS-001, #319 item 7): a
    // Periodic thread exports a single `{thread}-compute`; every other protocol
    // exports `{thread}-initialize` / `{thread}-compute` / `{thread}-finalize`.
    // This replaces the old opaque single `{thread}: func()` export so the world
    // and the generated Rust `Guest` impl expose the *same* lifecycle — the
    // shared `crate::Lifecycle` helper is the single source both derive from.
    wit.push_str(&format!("world {name}-world {{\n"));
    wit.push_str(&format!("    import {name}-ports;\n"));

    for &&child_idx in &child_threads {
        let child = inst.component(child_idx);
        let child_name = wit_ident(child.name.as_str());
        let dispatch = crate::dispatch_protocol(inst, child_idx);
        for method in crate::lifecycle_for(&dispatch).methods() {
            wit.push_str(&format!("    export {child_name}-{method}: func();\n"));
        }
    }

    wit.push_str("}\n");

    Ok(GeneratedFile {
        path: format!("wit/{name}.wit"),
        content: wit,
    })
}

/// WIT reserved words that must be `%`-escaped when used as identifiers.
/// (A representative set covering the WIT keywords an AADL-derived name could
/// realistically collide with.)
const WIT_KEYWORDS: &[&str] = &[
    "use",
    "type",
    "func",
    "record",
    "enum",
    "flags",
    "variant",
    "resource",
    "interface",
    "world",
    "import",
    "export",
    "package",
    "include",
    "as",
    "from",
    "static",
    "constructor",
    "list",
    "option",
    "result",
    "tuple",
    "future",
    "stream",
    "bool",
    "u8",
    "u16",
    "u32",
    "u64",
    "s8",
    "s16",
    "s32",
    "s64",
    "f32",
    "f64",
    "char",
    "string",
];

/// Sanitize an arbitrary AADL identifier into a valid WIT identifier.
///
/// WIT identifiers are kebab-case (`word ('-' word)*`, each `word` matching
/// `[a-z][a-z0-9]*`), NOT the Rust `snake_case` produced by
/// [`crate::sanitize_ident`]. Underscores and other separators become hyphens,
/// words that would start with a digit are letter-prefixed, and collisions with
/// WIT keywords are `%`-escaped. See issue #254.
///
/// `pub(crate)` so `rust_gen` can derive world-export / `Guest`-method names that
/// exactly match the WIT this module emits (REQ-CODEGEN-WIT-RECORDS-001 #319 item 7).
pub(crate) fn wit_ident(name: &str) -> String {
    // Split into lowercase alphanumeric words on any run of separators
    // (`_`, `.`, `-`, whitespace, etc.).
    let mut words: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            // Break camelCase / PascalCase boundaries: an uppercase letter that
            // follows a lowercase letter or digit starts a new word, so
            // `EepromSnapshot` -> `eeprom-snapshot` (issue #319 item 6) instead
            // of the collapsed `eepromsnapshot`.
            if ch.is_ascii_uppercase()
                && cur
                    .chars()
                    .last()
                    .is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit())
            {
                words.push(std::mem::take(&mut cur));
            }
            cur.push(ch.to_ascii_lowercase());
        } else if !cur.is_empty() {
            words.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }

    // Each WIT word must start with a letter; prefix a leading-digit word.
    for w in &mut words {
        if w.starts_with(|c: char| c.is_ascii_digit()) {
            w.insert(0, 'n');
        }
    }

    if words.is_empty() {
        return "unnamed".to_string();
    }

    let joined = words.join("-");

    // `%`-escape WIT keywords (only meaningful for single-word identifiers).
    if is_wit_keyword(&joined) {
        return format!("%{joined}");
    }
    joined
}

/// True when `id` is a WIT keyword and must be `%`-escaped as an identifier.
pub(crate) fn is_wit_keyword(id: &str) -> bool {
    WIT_KEYWORDS.contains(&id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use spar_hir_def::instance::SystemInstance;
    use spar_hir_def::name::Name;
    use spar_hir_def::resolver::GlobalScope;

    fn build_test_instance() -> (GlobalScope, SystemInstance) {
        let aadl = r#"
package TestPkg
public
    data Sample
    end Sample;

    data Clock64
        properties
            Data_Size => 8 Bytes;
    end Clock64;

    data Flag8
        properties
            Data_Size => 1 Bytes;
    end Flag8;

    process Controller
        features
            sensor_in: in data port;
            cmd_out: out data port;
            message_in: in event data port Sample;
            announce_out: out event data port Sample;
            clock_in: in event data port Clock64;
            flag_in: in event data port Flag8;
    end Controller;

    process implementation Controller.Impl
        subcomponents
            ctrl_thread: thread CtrlThread.Impl;
    end Controller.Impl;

    thread CtrlThread
    end CtrlThread;

    thread implementation CtrlThread.Impl
    end CtrlThread.Impl;

    system Top
    end Top;

    system implementation Top.Impl
        subcomponents
            ctrl: process Controller.Impl;
    end Top.Impl;
end TestPkg;
"#;

        let db = spar_hir_def::HirDefDatabase::default();
        let sf = spar_base_db::SourceFile::new(&db, "test.aadl".to_string(), aadl.to_string());
        let tree = spar_hir_def::file_item_tree(&db, sf);
        let scope = GlobalScope::from_trees(vec![tree]);
        let inst = SystemInstance::instantiate(
            &scope,
            &Name::new("TestPkg"),
            &Name::new("Top"),
            &Name::new("Impl"),
        );
        (scope, inst)
    }

    #[test]
    fn wit_gen_produces_output() {
        let (scope, inst) = build_test_instance();
        // Find the process instance
        let proc_idx = inst
            .all_components()
            .find(|(_, c)| c.category == ComponentCategory::Process)
            .map(|(idx, _)| idx);

        if let Some(idx) = proc_idx {
            let file = generate_wit(&inst, &scope, idx).expect("wit generation should succeed");
            assert!(file.path.ends_with(".wit"));
            assert!(file.content.contains("package"));
            assert!(file.content.contains("world"));
        }
    }

    /// Regression guard for #254: the generated WIT must parse + resolve under
    /// `wit-parser` — no invalid identifiers (underscores), no references to
    /// undefined types. Without this, `spar codegen --format wit` could emit
    /// files that only fail later in `wasm-tools` / `wit-bindgen`.
    #[test]
    fn generated_wit_is_valid_and_bindable() {
        let (scope, inst) = build_test_instance();
        let idx = inst
            .all_components()
            .find(|(_, c)| c.category == ComponentCategory::Process)
            .map(|(idx, _)| idx)
            .expect("test model has a process");
        let file = generate_wit(&inst, &scope, idx).expect("wit generation should succeed");

        // No stray underscores in the emitted WIT (kebab-case only). The header
        // comment echoes the AADL names, so check the body after it.
        let body: String = file
            .content
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !body.contains('_'),
            "WIT body must be kebab-case (no underscores):\n{body}"
        );

        // The classifier-typed ports must have produced a `type` definition so
        // the interface resolves rather than referencing an undefined type.
        assert!(
            body.contains("type sample = list<u8>;"),
            "expected a type alias for the `Sample` data type:\n{body}"
        );

        // Scalar Data_Size maps to precise WIT scalars (REQ-CODEGEN-WIT-TYPES):
        // Clock64 declares 8 Bytes -> u64, Flag8 declares 1 Bytes -> u8;
        // Sample declares nothing -> stays list<u8> (asserted above).
        assert!(
            body.contains("type clock64 = u64;"),
            "8-byte Data_Size must map to u64:\n{body}"
        );
        assert!(
            body.contains("type flag8 = u8;"),
            "1-byte Data_Size must map to u8:\n{body}"
        );

        // Authoritative check: feed the WIT to wit-parser. push_str errors on
        // invalid identifiers OR references to undefined types.
        let mut resolve = wit_parser::Resolve::new();
        resolve
            .push_str("generated.wit", &file.content)
            .unwrap_or_else(|e| {
                panic!(
                    "generated WIT failed to parse/resolve: {e}\n---\n{}",
                    file.content
                )
            });
    }

    #[test]
    fn wit_ident_kebab_cases() {
        // The exact identifiers from issue #254.
        assert_eq!(wit_ident("Wohl_Matter"), "wohl-matter");
        assert_eq!(wit_ident("message_in"), "message-in");
        assert_eq!(wit_ident("announce_out"), "announce-out");
        // Dotted + mixed separators collapse to single hyphens.
        assert_eq!(wit_ident("Ctrl.Impl"), "ctrl-impl");
        assert_eq!(wit_ident("My-Thread"), "my-thread");
        // Leading-digit words get a letter prefix (WIT words start with a letter).
        assert_eq!(wit_ident("3d_pos"), "n3d-pos");
        // WIT keywords are %-escaped.
        assert_eq!(wit_ident("type"), "%type");
        assert_eq!(wit_ident("list"), "%list");
        // Degenerate input.
        assert_eq!(wit_ident("___"), "unnamed");
        assert_eq!(wit_ident(""), "unnamed");
    }

    /// Fixture for REQ-CODEGEN-WIT-RECORDS-001 (#319): a `data implementation`
    /// with scalar subcomponents (the real-world `EepromSnapshot.Impl` =
    /// u32 + u32 + u8 pattern), referenced by a process port.
    fn build_record_test_instance() -> (GlobalScope, SystemInstance) {
        let aadl = r#"
package RecPkg
public
    data Word32
        properties
            Data_Size => 4 Bytes;
    end Word32;

    data Byte8
        properties
            Data_Size => 1 Bytes;
    end Byte8;

    data EepromSnapshot
    end EepromSnapshot;

    data implementation EepromSnapshot.Impl
        subcomponents
            addr: data Word32;
            value: data Word32;
            flags: data Byte8;
    end EepromSnapshot.Impl;

    process Store
        features
            snapshot_in: in data port EepromSnapshot.Impl;
    end Store;

    process implementation Store.Impl
        subcomponents
            st_thread: thread StoreThread.Impl;
    end Store.Impl;

    thread StoreThread
    end StoreThread;

    thread implementation StoreThread.Impl
    end StoreThread.Impl;

    system Top
    end Top;

    system implementation Top.Impl
        subcomponents
            store: process Store.Impl;
    end Top.Impl;
end RecPkg;
"#;
        let db = spar_hir_def::HirDefDatabase::default();
        let sf = spar_base_db::SourceFile::new(&db, "rec.aadl".to_string(), aadl.to_string());
        let tree = spar_hir_def::file_item_tree(&db, sf);
        let scope = GlobalScope::from_trees(vec![tree]);
        let inst = SystemInstance::instantiate(
            &scope,
            &Name::new("RecPkg"),
            &Name::new("Top"),
            &Name::new("Impl"),
        );
        (scope, inst)
    }

    /// RED-before-green oracle for REQ-CODEGEN-WIT-RECORDS-001 (#319 items 1,3,6):
    /// an AADL `data implementation` with scalar subcomponents must generate a
    /// WIT `record` with one typed field per subcomponent — NOT an opaque
    /// `list<u8>` blob (which would need `cabi_realloc` at the ABI boundary,
    /// defeating no_alloc). Currently RED: wit_gen emits `type ... = list<u8>`.
    #[test]
    fn data_implementation_becomes_wit_record() {
        let (scope, inst) = build_record_test_instance();
        let idx = inst
            .all_components()
            .find(|(_, c)| c.category == ComponentCategory::Process)
            .map(|(idx, _)| idx)
            .expect("test model has a process");
        let file = generate_wit(&inst, &scope, idx).expect("wit generation should succeed");
        let body: String = file
            .content
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");

        // Must NOT degrade the structured type to an opaque byte blob.
        assert!(
            !body.contains("= list<u8>"),
            "data implementation must NOT degrade to list<u8>:\n{body}"
        );
        // Must emit a typed record (name kebab-cased with PascalCase boundaries
        // preserved: EepromSnapshot.Impl -> eeprom-snapshot, #709 item 1c).
        assert!(
            body.contains("record eeprom-snapshot {"),
            "expected a WIT record for EepromSnapshot.Impl:\n{body}"
        );
        // One typed field per scalar subcomponent (4B->u32, 4B->u32, 1B->u8).
        for field in ["addr: u32", "value: u32", "flags: u8"] {
            assert!(
                body.contains(field),
                "expected record field `{field}`:\n{body}"
            );
        }

        // The record must be VALID, bindable WIT — not just string-present.
        // wit-parser rejects malformed records / undefined type references.
        let mut resolve = wit_parser::Resolve::new();
        resolve
            .push_str("record.wit", &file.content)
            .unwrap_or_else(|e| {
                panic!(
                    "generated record WIT failed to parse/resolve: {e}\n---\n{}",
                    file.content
                )
            });
    }

    /// Fixture for the hard-error path: a record with fields that CANNOT be
    /// encoded without heap allocation — a 3-byte scalar (no WIT integer) and an
    /// opaque type (no Data_Size, no fields).
    fn build_bad_record_instance() -> (GlobalScope, SystemInstance) {
        let aadl = r#"
package BadPkg
public
    data Word32
        properties
            Data_Size => 4 Bytes;
    end Word32;

    data Odd3
        properties
            Data_Size => 3 Bytes;
    end Odd3;

    data Blob
    end Blob;

    data BadRecord
    end BadRecord;

    data implementation BadRecord.Impl
        subcomponents
            good: data Word32;
            odd: data Odd3;
            blob: data Blob;
    end BadRecord.Impl;

    process BadStore
        features
            in_port: in data port BadRecord.Impl;
    end BadStore;

    process implementation BadStore.Impl
        subcomponents
            th: thread BadThread.Impl;
    end BadStore.Impl;

    thread BadThread
    end BadThread;

    thread implementation BadThread.Impl
    end BadThread.Impl;

    system Top
    end Top;

    system implementation Top.Impl
        subcomponents
            store: process BadStore.Impl;
    end Top.Impl;
end BadPkg;
"#;
        let db = spar_hir_def::HirDefDatabase::default();
        let sf = spar_base_db::SourceFile::new(&db, "bad.aadl".to_string(), aadl.to_string());
        let tree = spar_hir_def::file_item_tree(&db, sf);
        let scope = GlobalScope::from_trees(vec![tree]);
        let inst = SystemInstance::instantiate(
            &scope,
            &Name::new("BadPkg"),
            &Name::new("Top"),
            &Name::new("Impl"),
        );
        (scope, inst)
    }

    /// Oracle for the user-chosen hard-error policy (REQ-CODEGEN-WIT-RECORDS-001,
    /// #319): a record field that cannot be a no_alloc scalar makes codegen
    /// REFUSE (return an error) rather than silently emit an allocating
    /// `list<u8>`. Both offending fields must be reported; the good field must
    /// not appear as an error.
    #[test]
    fn non_encodable_record_field_is_a_hard_error() {
        let (scope, inst) = build_bad_record_instance();
        let idx = inst
            .all_components()
            .find(|(_, c)| c.category == ComponentCategory::Process)
            .map(|(idx, _)| idx)
            .expect("test model has a process");

        let err = generate_wit(&inst, &scope, idx)
            .expect_err("codegen must refuse a record with non-encodable fields");

        // The 3-byte field and the opaque field are both reported…
        assert!(
            err.errors.iter().any(|e| e.contains("`odd`")),
            "expected a hard error naming the 3-byte field `odd`: {:?}",
            err.errors
        );
        assert!(
            err.errors.iter().any(|e| e.contains("`blob`")),
            "expected a hard error naming the opaque field `blob`: {:?}",
            err.errors
        );
        // …and the representable `good` field is NOT flagged.
        assert!(
            !err.errors.iter().any(|e| e.contains("`good`")),
            "the representable u32 field `good` must not be an error: {:?}",
            err.errors
        );
    }

    /// Fixture with signed / float / unsigned scalar fields (Data Modeling Annex
    /// `Number_Representation` / `Data_Representation` properties).
    fn build_signed_float_instance() -> (GlobalScope, SystemInstance) {
        let aadl = r#"
package NumPkg
public
    data FloatWord
        properties
            Data_Size => 4 Bytes;
            Data_Representation => Float;
    end FloatWord;

    data SignedWord
        properties
            Data_Size => 4 Bytes;
            Number_Representation => Signed;
    end SignedWord;

    data Ushort
        properties
            Data_Size => 2 Bytes;
    end Ushort;

    data Reading
    end Reading;

    data implementation Reading.Impl
        subcomponents
            temp: data FloatWord;
            offset: data SignedWord;
            count: data Ushort;
    end Reading.Impl;

    process Store
        features
            snapshot_in: in data port Reading.Impl;
    end Store;

    process implementation Store.Impl
        subcomponents
            st_thread: thread StoreThread.Impl;
    end Store.Impl;

    thread StoreThread
    end StoreThread;

    thread implementation StoreThread.Impl
    end StoreThread.Impl;

    system Top
    end Top;

    system implementation Top.Impl
        subcomponents
            store: process Store.Impl;
    end Top.Impl;
end NumPkg;
"#;
        let db = spar_hir_def::HirDefDatabase::default();
        let sf = spar_base_db::SourceFile::new(&db, "num.aadl".to_string(), aadl.to_string());
        let tree = spar_hir_def::file_item_tree(&db, sf);
        let scope = GlobalScope::from_trees(vec![tree]);
        let inst = SystemInstance::instantiate(
            &scope,
            &Name::new("NumPkg"),
            &Name::new("Top"),
            &Name::new("Impl"),
        );
        (scope, inst)
    }

    /// Oracle for signed/float mapping (REQ-CODEGEN-WIT-RECORDS-001, #319 P2c):
    /// `Data_Representation => Float` maps to `f32`/`f64`, `Number_Representation
    /// => Signed` to `s8..s64`, and unspecified stays unsigned `u*`.
    #[test]
    fn record_fields_honor_signedness_and_float() {
        let (scope, inst) = build_signed_float_instance();
        let idx = inst
            .all_components()
            .find(|(_, c)| c.category == ComponentCategory::Process)
            .map(|(idx, _)| idx)
            .expect("test model has a process");
        let file = generate_wit(&inst, &scope, idx).expect("wit generation should succeed");
        let body: String = file
            .content
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");

        for field in ["temp: f32", "offset: s32", "count: u16"] {
            assert!(
                body.contains(field),
                "expected record field `{field}` (signed/float mapping):\n{body}"
            );
        }

        // Still valid, bindable WIT.
        let mut resolve = wit_parser::Resolve::new();
        resolve
            .push_str("num.wit", &file.content)
            .unwrap_or_else(|e| {
                panic!("generated WIT failed to parse: {e}\n---\n{}", file.content)
            });
    }

    /// #709 item 1: `Data_Representation => Boolean` maps to WIT `bool`, for the
    /// built-in `Base_Types::Boolean` (no `Data_Size`), for a local Boolean
    /// that declares a size, and for a port typed by Boolean directly.
    #[test]
    fn boolean_representation_becomes_wit_bool() {
        let aadl = r#"
package BoolPkg
public
    with Base_Types;

    data WideFlag
        properties
            Data_Model::Data_Representation => Boolean;
            Data_Size => 4 Bytes;
    end WideFlag;

    data Status
    end Status;

    data implementation Status.Impl
        subcomponents
            armed: data Base_Types::Boolean;
            healthy: data WideFlag;
            count: data Base_Types::Unsigned_8;
    end Status.Impl;

    process Ctl
        features
            status_in: in data port Status.Impl;
            enable_in: in data port Base_Types::Boolean;
    end Ctl;

    process implementation Ctl.Impl
    end Ctl.Impl;

    system Top
    end Top;

    system implementation Top.Impl
        subcomponents
            ctl: process Ctl.Impl;
    end Top.Impl;
end BoolPkg;
"#;
        let db = spar_hir_def::HirDefDatabase::default();
        let sf = spar_base_db::SourceFile::new(&db, "bool.aadl".to_string(), aadl.to_string());
        let tree = spar_hir_def::file_item_tree(&db, sf);
        let scope = GlobalScope::from_trees(vec![tree]);
        let inst = SystemInstance::instantiate(
            &scope,
            &Name::new("BoolPkg"),
            &Name::new("Top"),
            &Name::new("Impl"),
        );
        let idx = inst
            .all_components()
            .find(|(_, c)| c.category == ComponentCategory::Process)
            .map(|(idx, _)| idx)
            .expect("test model has a process");
        let file = generate_wit(&inst, &scope, idx).expect("wit generation should succeed");
        let body: String = file
            .content
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");

        for want in [
            "armed: bool",
            "healthy: bool",
            "count: u8",
            "type base-types-boolean = bool;",
        ] {
            assert!(body.contains(want), "expected `{want}`:\n{body}");
        }
        assert!(
            !body.contains("list<u8>"),
            "no opaque type expected:\n{body}"
        );

        let mut resolve = wit_parser::Resolve::new();
        resolve
            .push_str("bool.wit", &file.content)
            .unwrap_or_else(|e| {
                panic!("generated WIT failed to parse: {e}\n---\n{}", file.content)
            });
    }

    /// Fixture with a NESTED record: `Packet.Impl` has a field whose type is
    /// itself a record (`Header.Impl`).
    fn build_nested_record_instance() -> (GlobalScope, SystemInstance) {
        let aadl = r#"
package NestPkg
public
    data Word16
        properties
            Data_Size => 2 Bytes;
    end Word16;

    data Byte
        properties
            Data_Size => 1 Bytes;
    end Byte;

    data Word32
        properties
            Data_Size => 4 Bytes;
    end Word32;

    data Header
    end Header;

    data implementation Header.Impl
        subcomponents
            hi: data Word16;
            lo: data Byte;
    end Header.Impl;

    data Packet
    end Packet;

    data implementation Packet.Impl
        subcomponents
            head: data Header.Impl;
            body: data Word32;
    end Packet.Impl;

    process Store
        features
            snapshot_in: in data port Packet.Impl;
    end Store;

    process implementation Store.Impl
        subcomponents
            st_thread: thread StoreThread.Impl;
    end Store.Impl;

    thread StoreThread
    end StoreThread;

    thread implementation StoreThread.Impl
    end StoreThread.Impl;

    system Top
    end Top;

    system implementation Top.Impl
        subcomponents
            store: process Store.Impl;
    end Top.Impl;
end NestPkg;
"#;
        let db = spar_hir_def::HirDefDatabase::default();
        let sf = spar_base_db::SourceFile::new(&db, "nest.aadl".to_string(), aadl.to_string());
        let tree = spar_hir_def::file_item_tree(&db, sf);
        let scope = GlobalScope::from_trees(vec![tree]);
        let inst = SystemInstance::instantiate(
            &scope,
            &Name::new("NestPkg"),
            &Name::new("Top"),
            &Name::new("Impl"),
        );
        (scope, inst)
    }

    /// Oracle for nested records (REQ-CODEGEN-WIT-RECORDS-001, #319 P2b): a record
    /// field whose type is another `data implementation` becomes a nested WIT
    /// record, emitted dependency-first and referenced by name.
    #[test]
    fn nested_record_emits_inner_record_and_references_it() {
        let (scope, inst) = build_nested_record_instance();
        let idx = inst
            .all_components()
            .find(|(_, c)| c.category == ComponentCategory::Process)
            .map(|(idx, _)| idx)
            .expect("test model has a process");
        let file = generate_wit(&inst, &scope, idx).expect("wit generation should succeed");
        let body: String = file
            .content
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");

        // Inner record with its scalar fields…
        assert!(
            body.contains("record header {"),
            "expected nested record `header`:\n{body}"
        );
        for field in ["hi: u16", "lo: u8"] {
            assert!(
                body.contains(field),
                "expected inner field `{field}`:\n{body}"
            );
        }
        // …and the outer record referencing it by type name (not list<u8>).
        assert!(
            body.contains("record packet {"),
            "expected outer record `packet`:\n{body}"
        );
        assert!(
            body.contains("head: header"),
            "outer record must reference the nested record by name:\n{body}"
        );
        assert!(
            body.contains("body: u32"),
            "expected outer scalar field `body: u32`:\n{body}"
        );
        assert!(
            !body.contains("= list<u8>"),
            "nested record must NOT fall back to list<u8>:\n{body}"
        );

        // The nested record must be declared BEFORE the outer that references it,
        // and the whole thing must bind under wit-parser.
        let inner_at = body.find("record header").unwrap();
        let outer_at = body.find("record packet").unwrap();
        assert!(
            inner_at < outer_at,
            "nested record must be emitted dependency-first:\n{body}"
        );
        let mut resolve = wit_parser::Resolve::new();
        resolve
            .push_str("nest.wit", &file.content)
            .unwrap_or_else(|e| {
                panic!(
                    "nested-record WIT failed to parse: {e}\n---\n{}",
                    file.content
                )
            });
    }

    /// Fixture for REQ-CODEGEN-WIT-ARRAY-001 (#345): a Data Modeling Annex
    /// `Array` data type — `Data_Representation => Array`, a `Base_Type`
    /// classifier, and a fixed `Dimension` — the real jess NavState case
    /// (16 × f32). Also declares an UNBOUNDED array (no `Dimension`), an
    /// array with the maintainer's exact `(classifier(...))` / `(16)`
    /// list-wrapped property syntax, and a NEGATIVE control (Array with no
    /// `Base_Type`, which must stay opaque). Referenced by process ports.
    fn build_array_test_instance() -> (GlobalScope, SystemInstance) {
        let aadl = r#"
package ArrPkg
public
    data Float32
        properties
            Data_Size => 4 Bytes;
            Data_Representation => Float;
    end Float32;

    -- Fixed 16 x f32 (the #345 NavState message). Maintainer's exact
    -- list-wrapped Base_Type / Dimension syntax.
    data VehicleState
        properties
            Data_Representation => Array;
            Base_Type => (classifier(Float32));
            Dimension => (16);
    end VehicleState;

    -- Unbounded array (no Dimension) -> list<f32>.
    data Samples
        properties
            Data_Representation => Array;
            Base_Type => (classifier(Float32));
    end Samples;

    -- Array with no Base_Type -> must stay opaque (list<u8>), not fabricated.
    data Mystery
        properties
            Data_Representation => Array;
            Dimension => (8);
    end Mystery;

    -- Element with NO Data_Size (an unsized Float, like the standard
    -- Base_Types::Float): the element does not resolve to a concrete WIT
    -- type, so the array must NOT be fabricated -> stays opaque list<u8>.
    data UnsizedF
        properties
            Data_Representation => Float;
    end UnsizedF;

    data Blurry
        properties
            Data_Representation => Array;
            Base_Type => (classifier(UnsizedF));
            Dimension => (4);
    end Blurry;

    process Estimator
        features
            state_out: out data port VehicleState;
            samples_out: out data port Samples;
            mystery_out: out data port Mystery;
            blurry_out: out data port Blurry;
    end Estimator;

    process implementation Estimator.Impl
        subcomponents
            est_thread: thread EstThread.Impl;
    end Estimator.Impl;

    thread EstThread
    end EstThread;

    thread implementation EstThread.Impl
    end EstThread.Impl;

    system Top
    end Top;

    system implementation Top.Impl
        subcomponents
            est: process Estimator.Impl;
    end Top.Impl;
end ArrPkg;
"#;
        let db = spar_hir_def::HirDefDatabase::default();
        let sf = spar_base_db::SourceFile::new(&db, "arr.aadl".to_string(), aadl.to_string());
        let tree = spar_hir_def::file_item_tree(&db, sf);
        let scope = GlobalScope::from_trees(vec![tree]);
        let inst = SystemInstance::instantiate(
            &scope,
            &Name::new("ArrPkg"),
            &Name::new("Top"),
            &Name::new("Impl"),
        );
        (scope, inst)
    }

    /// RED-before-green oracle for REQ-CODEGEN-WIT-ARRAY-001 (#345): an AADL
    /// `data` type with `Data_Representation => Array` + `Base_Type` + a fixed
    /// `Dimension` must generate a bounded WIT `list<T, N>` (no `cabi_realloc`),
    /// NOT the opaque `list<u8>` blob. An unbounded array (no `Dimension`) is a
    /// plain `list<T>`, and an Array with no `Base_Type` stays opaque.
    #[test]
    fn array_data_type_becomes_wit_list() {
        let (scope, inst) = build_array_test_instance();
        let idx = inst
            .all_components()
            .find(|(_, c)| c.category == ComponentCategory::Process)
            .map(|(idx, _)| idx)
            .expect("test model has a process");
        let file = generate_wit(&inst, &scope, idx).expect("wit generation should succeed");
        let body: String = file
            .content
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");

        // Fixed Dimension -> bounded fixed-size list of the element scalar.
        assert!(
            body.contains("type vehicle-state = list<f32, 16>;"),
            "fixed Array must map to `list<f32, 16>`, not opaque:\n{body}"
        );
        // Unbounded array -> plain list<f32>.
        assert!(
            body.contains("type samples = list<f32>;"),
            "unbounded Array must map to `list<f32>`:\n{body}"
        );
        // No Base_Type -> the element is unknown, so it must NOT be fabricated;
        // it stays the legacy opaque byte buffer.
        assert!(
            body.contains("type mystery = list<u8>;"),
            "Array with no Base_Type must stay opaque `list<u8>`:\n{body}"
        );
        // Unsized element (Float with no Data_Size, like standard
        // Base_Types::Float) -> element does not resolve, so the array must NOT
        // be fabricated; it stays opaque `list<u8>` (no regression, no error).
        assert!(
            body.contains("type blurry = list<u8>;"),
            "Array with an unsized element must stay opaque `list<u8>`:\n{body}"
        );

        // Authoritative: the fixed-size list must PARSE + RESOLVE under
        // wit-parser (proves `list<f32, 16>` is real, bindable WIT).
        let mut resolve = wit_parser::Resolve::new();
        resolve
            .push_str("array.wit", &file.content)
            .unwrap_or_else(|e| {
                panic!(
                    "generated array WIT failed to parse/resolve: {e}\n---\n{}",
                    file.content
                )
            });
    }

    /// Fixture: a `data implementation` record whose field is itself an Array
    /// data type (`nav: VehicleState` where VehicleState is 16 x f32).
    fn build_record_with_array_field_instance() -> (GlobalScope, SystemInstance) {
        let aadl = r#"
package RecArrPkg
public
    data Float32
        properties
            Data_Size => 4 Bytes;
            Data_Representation => Float;
    end Float32;

    data Word32
        properties
            Data_Size => 4 Bytes;
    end Word32;

    data VehicleState
        properties
            Data_Representation => Array;
            Base_Type => (classifier(Float32));
            Dimension => (16);
    end VehicleState;

    data Frame
    end Frame;

    data implementation Frame.Impl
        subcomponents
            seq: data Word32;
            nav: data VehicleState;
    end Frame.Impl;

    process Store
        features
            frame_in: in data port Frame.Impl;
    end Store;

    process implementation Store.Impl
        subcomponents
            th: thread StoreThread.Impl;
    end Store.Impl;

    thread StoreThread
    end SinkThread;

    thread implementation StoreThread.Impl
    end StoreThread.Impl;

    system Top
    end Top;

    system implementation Top.Impl
        subcomponents
            store: process Store.Impl;
    end Top.Impl;
end RecArrPkg;
"#;
        let db = spar_hir_def::HirDefDatabase::default();
        let sf = spar_base_db::SourceFile::new(&db, "recarr.aadl".to_string(), aadl.to_string());
        let tree = spar_hir_def::file_item_tree(&db, sf);
        let scope = GlobalScope::from_trees(vec![tree]);
        let inst = SystemInstance::instantiate(
            &scope,
            &Name::new("RecArrPkg"),
            &Name::new("Top"),
            &Name::new("Impl"),
        );
        (scope, inst)
    }

    /// Oracle for an Array-typed record FIELD (#345): a record subcomponent whose
    /// type is an Array data type becomes a `field: list<T, N>` inside the WIT
    /// record — the element resolves recursively through `shape_wit_type`.
    #[test]
    fn record_field_of_array_type_becomes_list() {
        let (scope, inst) = build_record_with_array_field_instance();
        let idx = inst
            .all_components()
            .find(|(_, c)| c.category == ComponentCategory::Process)
            .map(|(idx, _)| idx)
            .expect("test model has a process");
        let file = generate_wit(&inst, &scope, idx).expect("wit generation should succeed");
        let body: String = file
            .content
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");

        assert!(
            body.contains("record frame {"),
            "expected record `frame`:\n{body}"
        );
        assert!(
            body.contains("seq: u32"),
            "expected scalar field `seq: u32`:\n{body}"
        );
        assert!(
            body.contains("nav: list<f32, 16>"),
            "Array-typed record field must be `list<f32, 16>`:\n{body}"
        );

        let mut resolve = wit_parser::Resolve::new();
        resolve
            .push_str("recarr.wit", &file.content)
            .unwrap_or_else(|e| {
                panic!(
                    "record-with-array WIT failed to parse/resolve: {e}\n---\n{}",
                    file.content
                )
            });
    }
}
