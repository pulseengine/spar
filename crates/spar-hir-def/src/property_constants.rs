//! Property constants (`Set::Name`) in property values.
//!
//! A name such as `Project::Tick` lowers to [`PropertyExpr::Enum`], like an
//! enumeration literal: only the property sets of the whole model tell the two
//! apart. Instantiation puts the constant's value in its place, so that every
//! reader sees `10 ms` and none has to know about constants. A name that is no
//! constant of a loaded property set stays as it is.

use crate::item_tree::{BinaryOpKind, PropertyExpr};
use crate::resolver::GlobalScope;

/// How many constants may be defined through each other. Real models use one
/// or two; the limit keeps the recursion short.
const MAX_DEPTH: usize = 32;

/// `expr` with every property constant replaced by its value, or `None` if it
/// holds none.
///
/// `spend` is told how many bytes each constant copies and answers whether
/// more may be copied: constants that each name another one twice double the
/// value at every step. A constant defined through itself keeps its name.
pub(crate) fn insert_constants(
    expr: &PropertyExpr,
    scope: &GlobalScope,
    spend: &mut dyn FnMut(usize) -> bool,
) -> Option<PropertyExpr> {
    insert(expr, scope, spend, &mut Vec::new())
}

/// `open` holds the constants whose values are being read, in lower case.
fn insert(
    expr: &PropertyExpr,
    scope: &GlobalScope,
    spend: &mut dyn FnMut(usize) -> bool,
    open: &mut Vec<String>,
) -> Option<PropertyExpr> {
    let mut part = |e: &PropertyExpr| insert(e, scope, spend, open);
    match expr {
        PropertyExpr::Enum(name) => {
            let signed = name.as_str().strip_prefix('-');
            let constant = signed.unwrap_or(name.as_str());
            let value = scope.property_constant(constant)?;
            let key = constant.to_ascii_lowercase();
            if open.len() >= MAX_DEPTH || open.contains(&key) {
                return None;
            }
            if !spend(256 + 8 * property_text(value).len()) {
                return None;
            }
            open.push(key);
            let value = insert(value, scope, spend, open).unwrap_or_else(|| value.clone());
            open.pop();
            if signed.is_some() {
                negated(value)
            } else {
                Some(value)
            }
        }
        PropertyExpr::List(items) => {
            let new: Vec<_> = items.iter().map(&mut part).collect();
            new.iter().any(Option::is_some).then(|| {
                let pairs = new.into_iter().zip(items);
                PropertyExpr::List(
                    pairs
                        .map(|(n, old)| n.unwrap_or_else(|| old.clone()))
                        .collect(),
                )
            })
        }
        PropertyExpr::Record(fields) => {
            let new: Vec<_> = fields.iter().map(|(_, v)| part(v)).collect();
            new.iter().any(Option::is_some).then(|| {
                let pairs = new.into_iter().zip(fields);
                let field = |(n, (name, old)): (Option<_>, &(_, PropertyExpr))| {
                    (Clone::clone(name), n.unwrap_or_else(|| old.clone()))
                };
                PropertyExpr::Record(pairs.map(field).collect())
            })
        }
        PropertyExpr::Range { min, max, delta } => {
            let new_min = part(min);
            let new_max = part(max);
            let new_delta = delta.as_deref().and_then(part);
            if new_min.is_none() && new_max.is_none() && new_delta.is_none() {
                return None;
            }
            Some(PropertyExpr::Range {
                min: new_min.map_or_else(|| min.clone(), Box::new),
                max: new_max.map_or_else(|| max.clone(), Box::new),
                delta: new_delta.map(Box::new).or_else(|| delta.clone()),
            })
        }
        _ => None,
    }
}

/// `-value`, for a number.
fn negated(value: PropertyExpr) -> Option<PropertyExpr> {
    match value {
        PropertyExpr::Integer(v, unit) => Some(PropertyExpr::Integer(v.checked_neg()?, unit)),
        PropertyExpr::Real(v, unit) => {
            let v = match v.strip_prefix('-') {
                Some(positive) => positive.to_string(),
                None => format!("-{v}"),
            };
            Some(PropertyExpr::Real(v, unit))
        }
        _ => None,
    }
}

/// `expr` as AADL text, spaced as the text of a written value is: some readers
/// take a value from its text.
pub(crate) fn property_text(expr: &PropertyExpr) -> String {
    let number = |v: &dyn std::fmt::Display, unit: &Option<crate::Name>| match unit {
        Some(unit) => format!("{v} {unit}"),
        None => v.to_string(),
    };
    match expr {
        PropertyExpr::Integer(v, unit) => number(v, unit),
        PropertyExpr::Real(v, unit) => number(v, unit),
        PropertyExpr::StringLit(s) => format!("\"{s}\""),
        PropertyExpr::Boolean(b) => b.to_string(),
        PropertyExpr::Enum(name) => name.to_string(),
        PropertyExpr::List(items) => {
            let items: Vec<_> = items.iter().map(property_text).collect();
            format!("({})", items.join(", "))
        }
        PropertyExpr::Record(fields) => {
            let field = |(n, v): &(crate::Name, _)| format!("{n} => {}; ", property_text(v));
            let fields: String = fields.iter().map(field).collect();
            format!("[{}]", fields.trim_end())
        }
        PropertyExpr::Range { min, max, delta } => {
            let delta = delta
                .as_deref()
                .map(|d| format!(" delta {}", property_text(d)));
            let (min, max) = (property_text(min), property_text(max));
            format!("{min} .. {max}{}", delta.unwrap_or_default())
        }
        PropertyExpr::ClassifierValue(c) => format!("classifier ({c})"),
        PropertyExpr::ReferenceValue(path) => format!("reference ({path})"),
        PropertyExpr::ComputedValue(name) => format!("compute ({name})"),
        PropertyExpr::UnitValue(value, unit) => format!("{} {unit}", property_text(value)),
        PropertyExpr::BinaryOp { op, lhs, rhs } => {
            let op = match op {
                BinaryOpKind::Add => '+',
                BinaryOpKind::Sub => '-',
                BinaryOpKind::Mul => '*',
                BinaryOpKind::Div => '/',
            };
            format!("{} {op} {}", property_text(lhs), property_text(rhs))
        }
        PropertyExpr::ValueRef(name) => format!("value ({name})"),
        PropertyExpr::Opaque(text) => text.clone(),
    }
}

#[cfg(test)]
mod tests {
    use crate::instance::SystemInstance;
    use crate::{GlobalScope, HirDefDatabase, Name, file_item_tree};

    const SETS: &str = "property set K is\n\
        Tick : constant Time => 10 ms;\n\
        Tock : constant Time => K::Tick;\n\
        Real : constant aadlreal => 2.5;\n\
        Low : constant aadlinteger => 5;\n\
        Span : constant Time_Range => 1 ms .. K::Tick;\n\
        Ring_A : constant Time => K::Ring_B;\n\
        Ring_B : constant Time => K::Ring_A;\n\
        Files : constant list of aadlstring => (\"a\", \"b\");\n\
        P : aadlinteger applies to (all);\n\
        end K;\n";

    fn instance(body: &str, extra: &str, max: usize) -> Result<SystemInstance, String> {
        let src = format!(
            "{SETS}{extra}package T\npublic\nwith K;\n\
             thread W\nfeatures\no : out data port {{ K::P => K::Low; }};\nend W;\n\
             thread V\nfeatures\ni : in data port;\nend V;\n\
             process S\nmodes\nm1 : initial mode;\nm2 : mode;\nend S;\n\
             process implementation S.i\nsubcomponents\nw : thread W;\nv : thread V;\n\
             connections\nc : port w.o -> v.i {{ K::P => K::Low; }};\n\
             flows\ne : end to end flow w.f -> c -> v.f {{ Latency => 0 ms .. K::Tick; }};\n\
             properties\n{body}\nend S.i;\nend T;\n"
        );
        let db = HirDefDatabase::default();
        let file = spar_base_db::SourceFile::new(&db, "t.aadl".into(), src);
        let scope = GlobalScope::from_trees(vec![file_item_tree(&db, file)]);
        let [p, t, i] = ["T", "S", "i"].map(Name::new);
        SystemInstance::try_instantiate(&scope, &p, &t, &i, max).map_err(|e| e.to_string())
    }

    /// The root's value of `Q` after `Q => <value>`, as text; the typed value
    /// must say the same.
    fn root_value(value: &str) -> String {
        let inst = instance(&format!("X::Q => {value};"), "", 1000).unwrap();
        let props = inst.properties_for(inst.root);
        let text = props.get("X", "Q").unwrap().to_string();
        let typed = props.get_typed("X", "Q").unwrap();
        assert_eq!(super::property_text(typed), text, "{value}");
        text
    }

    #[test]
    fn a_constant_is_replaced_by_its_value_wherever_it_stands() {
        for (written, read) in [
            ("K::Tick", "10 ms"),
            ("k::TICK", "10 ms"),
            ("K::Tock", "10 ms"),
            ("K::Span", "1 ms .. 10 ms"),
            ("(K::Tick, 5 ms)", "(10 ms, 5 ms)"),
            ("1 ms .. K::Tick", "1 ms .. 10 ms"),
            ("[a => K::Tick; b => 1;]", "[a => 10 ms; b => 1;]"),
            ("K::Files", "(\"a\", \"b\")"),
            ("-K::Tick", "-10 ms"),
            ("-K::Real", "-2.5"),
        ] {
            assert_eq!(root_value(written), read, "{written}");
        }
    }

    #[test]
    fn other_names_stay_as_they_are() {
        // `K::P` is a property of the set, not a constant.
        for name in [
            "Periodic",
            "K::Nosuch",
            "Nosuch::Tick",
            "K::P",
            "-K::Nosuch",
        ] {
            assert_eq!(root_value(name), name);
        }
    }

    #[test]
    fn a_constant_defined_through_itself_keeps_a_name() {
        assert_eq!(root_value("K::Ring_A"), "K::Ring_A");
    }

    /// The limit counts constants inside constants, also where none names
    /// itself again.
    #[test]
    fn a_long_chain_of_constants_ends_with_a_name() {
        let mut set = "property set D is\nC0 : constant aadlinteger => 1;\n".to_string();
        for i in 1..=super::MAX_DEPTH {
            let last = i - 1;
            set += &format!("C{i} : constant aadlinteger => D::C{last};\n");
        }
        set += "end D;\n";
        let value = |start: usize| {
            let inst = instance(&format!("X::Q => D::C{start};"), &set, 1000).unwrap();
            let props = inst.properties_for(inst.root);
            props.get("X", "Q").unwrap().to_string()
        };
        assert_eq!(value(super::MAX_DEPTH - 1), "1");
        assert_eq!(value(super::MAX_DEPTH), "D::C0");
    }

    #[test]
    fn a_copy_is_counted_by_the_length_of_its_text() {
        let db = HirDefDatabase::default();
        let file = spar_base_db::SourceFile::new(&db, "k.aadl".into(), SETS.to_string());
        let scope = GlobalScope::from_trees(vec![file_item_tree(&db, file)]);
        let tick = crate::item_tree::PropertyExpr::Enum(Name::new("K::Tick"));
        let mut counted = Vec::new();
        let new = super::insert_constants(&tick, &scope, &mut |bytes| {
            counted.push(bytes);
            true
        });
        assert_eq!(super::property_text(&new.unwrap()), "10 ms");
        // 256 for the value and 8 for each character of `10 ms`.
        assert_eq!(counted, [296]);
        let none = super::insert_constants(&tick, &scope, &mut |_| false);
        assert!(none.is_none());
    }

    /// `Deadline => Period` takes the value, also when that is a constant.
    #[test]
    fn a_value_may_name_a_property_of_the_same_type() {
        for (written, read) in [
            ("Period => 9 ms; Deadline => Period;", "9 ms"),
            ("Period => K::Tick; Deadline => Period;", "10 ms"),
            // A priority is no time, and without a Period there is no value.
            ("Priority => 9; Deadline => Priority;", "Priority"),
            ("Deadline => Period;", "Period"),
            // Each names the other.
            ("Period => Deadline; Deadline => Period;", "Period"),
            // A value for one mode only, on either side.
            (
                "Period => 9 ms in modes (m1); Deadline => Period;",
                "Period",
            ),
            (
                "Period => 9 ms; Deadline => Period in modes (m1);",
                "Period",
            ),
        ] {
            let inst = instance(written, "", 1000).unwrap();
            let props = inst.properties_for(inst.root);
            assert_eq!(props.get("", "Deadline"), Some(read), "{written}");
        }
    }

    #[test]
    fn features_connections_flows_and_modal_values_are_covered() {
        let body = "X::Q => K::Tick in modes (m1), K::Tock in modes (m2);\n\
                    X::R => K::Tick applies to w;";
        let inst = instance(body, "", 1000).unwrap();
        let (feature, _) = inst
            .features
            .iter()
            .find(|(_, f)| f.name.as_str() == "o")
            .unwrap();
        assert_eq!(
            inst.properties_for_feature(feature).get("K", "P"),
            Some("5")
        );
        let (connection, _) = inst.connections.iter().next().unwrap();
        assert_eq!(
            inst.properties_for_connection(connection).get("K", "P"),
            Some("5")
        );
        let (_, flow) = inst.end_to_end_flows.iter().next().unwrap();
        assert_eq!(flow.properties.get("", "Latency"), Some("0 ms .. 10 ms"));
        let root = inst.properties_for(inst.root);
        let key = crate::properties::PropertyMap::key("X", "Q");
        let modal = root.modal_for_key(&key).unwrap();
        let texts: Vec<_> = modal
            .values
            .iter()
            .map(|v| v.value.value.as_str())
            .collect();
        assert_eq!(texts, ["10 ms", "10 ms"]);
        let (w, _) = inst
            .all_components()
            .find(|(_, c)| c.name.as_str() == "w")
            .unwrap();
        assert_eq!(inst.properties_for(w).get("X", "R"), Some("10 ms"));
    }

    #[test]
    fn constants_that_double_stop_at_the_limit() {
        let mut set = "property set D is\nC0 : constant aadlinteger => 1;\n".to_string();
        for i in 1..31 {
            let last = i - 1;
            set += &format!("C{i} : constant list of aadlinteger => (D::C{last}, D::C{last});\n");
        }
        set += "end D;\n";
        let error = instance("X::Q => D::C30;", &set, 1000).unwrap_err();
        assert!(error.contains("copies more than"), "{error}");
    }
}
