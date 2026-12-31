//! Property values spar cannot read.
//!
//! An accessor that cannot read a value answers "not set", and the analysis
//! then goes on as if the model had said nothing: `Period => 10 msx` takes a
//! thread out of the schedule, and the processor looks less loaded than it is.
//! This one check looks at every value of a property whose type spar knows and
//! gives an error for each that cannot be read. It runs before the analyses,
//! and commands that only produce a result refuse on it ([`refusal`]).
//!
//! It accepts what the accessors accept: a single value where a range is
//! declared, an integer where a real is, one element for a list, units in any
//! case. A property whose type spar does not know gives no finding.

use rustc_hash::FxHashMap;
use spar_hir_def::instance::{ComponentInstanceIdx, SystemInstance};
use spar_hir_def::item_tree::PropertyExpr;
use spar_hir_def::item_tree::lower::parse_property_value_from_text;
use spar_hir_def::properties::{PropertyMap, PropertySource, PropertyValue};
use spar_hir_def::resolver::CiName;
use spar_hir_def::standard_properties::property_declarations;

use crate::property_accessors::{SIZE_UNIT_FACTORS, TIME_UNIT_FACTORS};
use crate::transfer_time::{FIXED, PER_BYTE};
use crate::{Analysis, AnalysisDiagnostic, Severity, component_path};

pub const ANALYSIS_NAME: &str = "property_values";

/// Reports every property value spar cannot read.
pub struct PropertyValueAnalysis;

impl Analysis for PropertyValueAnalysis {
    fn name(&self) -> &str {
        ANALYSIS_NAME
    }

    fn analyze(&self, instance: &SystemInstance) -> Vec<AnalysisDiagnostic> {
        check(instance)
    }
}

/// An error for each value of a component, feature, connection or end-to-end
/// flow that spar cannot read, in the order of the instance model.
pub fn check(instance: &SystemInstance) -> Vec<AnalysisDiagnostic> {
    let mut diags = Vec::new();
    let known = &mut Known::default();
    for (idx, _) in instance.all_components() {
        let path = component_path(instance, idx);
        check_map(
            instance,
            instance.properties_for(idx),
            idx,
            path,
            known,
            &mut diags,
        );
    }
    let below = |owner, name: &spar_hir_def::Name| {
        let mut path = component_path(instance, owner);
        path.push(name.as_str().to_string());
        path
    };
    for (idx, feature) in instance.features.iter() {
        let (map, owner) = (instance.properties_for_feature(idx), feature.owner);
        check_map(
            instance,
            map,
            owner,
            below(owner, &feature.name),
            known,
            &mut diags,
        );
    }
    for (idx, connection) in instance.connections.iter() {
        let (map, owner) = (instance.properties_for_connection(idx), connection.owner);
        check_map(
            instance,
            map,
            owner,
            below(owner, &connection.name),
            known,
            &mut diags,
        );
    }
    for (_, flow) in instance.end_to_end_flows.iter() {
        let path = below(flow.owner, &flow.name);
        check_map(
            instance,
            &flow.properties,
            flow.owner,
            path,
            known,
            &mut diags,
        );
    }
    diags
}

/// The kinds of each property seen so far, by its key.
type Known = FxHashMap<(CiName, CiName), Vec<Kind>>;

/// Check the values of one element. Their references resolve from `holder`
/// unless the value says otherwise.
fn check_map(
    instance: &SystemInstance,
    map: &PropertyMap,
    holder: ComponentInstanceIdx,
    path: Vec<String>,
    known: &mut Known,
    diags: &mut Vec<AnalysisDiagnostic>,
) {
    // The map has no order; the findings need one.
    let mut entries: Vec<_> = map.iter().collect();
    entries.sort_by_cached_key(|(_, values)| values.first().map(|v| v.name.to_string()));
    for (key, values) in entries {
        // An inherited value is reported once, where it is declared.
        let inherited = |s: &PropertySource| matches!(s, PropertySource::Inherited { .. });
        if map.sources_for_key(key).iter().any(inherited) {
            continue;
        }
        let Some(name) = values.first().map(|v| &v.name) else {
            continue;
        };
        let set = name.property_set.as_ref().map_or("", |s| s.as_str());
        let kinds = (known.entry(key.clone()))
            .or_insert_with(|| kinds_of(set, name.property_name.as_str()));
        if kinds.is_empty() {
            continue;
        }
        let context = map.reference_context_for_key(key).unwrap_or(holder);
        let values: Vec<(&PropertyValue, String)> = match map.modal_for_key(key) {
            Some(modal) => (modal.values.iter())
                .map(|v| (&v.value, in_modes(&v.in_modes)))
                .collect(),
            None => values.iter().map(|v| (v, String::new())).collect(),
        };
        for (value, modes) in values {
            // Values from the parser always have a typed form.
            let parsed;
            let expr = match &value.typed_expr {
                Some(expr) => expr,
                None => match parse_property_value_from_text(&value.value) {
                    Some(expr) => {
                        parsed = expr;
                        &parsed
                    }
                    None => continue,
                },
            };
            let is_list = |k: &Kind| matches!(k, Kind::ListOf(_));
            let is_period = name.property_name.as_str().eq_ignore_ascii_case("Period");
            let is_zero = || number(expr).is_some_and(|n| n.value == Some(0.0));
            let problem = match map.named_property(value) {
                _ if value.is_append && !kinds.iter().any(is_list) => {
                    Some("it adds with +=> to a property that is no list".to_string())
                }
                None if is_period && is_zero() => Some("it is 0".to_string()),
                // `Deadline => Period` without a Period: a value the model does
                // not give, not one spar cannot read.
                Some(named) if map.values_for_key(&named).is_none() => None,
                Some(_) => Some(
                    "it names a property, which spar follows only from one value for all \
                     modes to another"
                        .to_string(),
                ),
                None => problem_with(expr, kinds, instance, context),
            };
            let Some(problem) = problem else {
                continue;
            };
            let expected: Vec<_> = kinds.iter().map(Kind::expected).collect();
            diags.push(AnalysisDiagnostic {
                severity: Severity::Error,
                message: format!(
                    "property '{}' has the value '{}'{modes}, which spar cannot read: \
                     {problem}; expected {}",
                    value.name,
                    shortened(&value.value),
                    expected.join(", or ")
                ),
                path: path.clone(),
                analysis: ANALYSIS_NAME.to_string(),
                data: None,
            });
        }
    }
}

fn in_modes(modes: &[spar_hir_def::Name]) -> String {
    if modes.is_empty() {
        return String::new();
    }
    let modes: Vec<_> = modes.iter().map(|m| m.as_str()).collect();
    format!(" in modes ({})", modes.join(", "))
}

/// A long list or record would hide the reason behind it.
fn shortened(value: &str) -> String {
    const MOST: usize = 80;
    match value.char_indices().nth(MOST) {
        Some((end, _)) => format!("{}...", &value[..end]),
        None => value.to_string(),
    }
}

// ── What a property holds ────────────────────────────────────────────

/// The number with a unit a property holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Quantity {
    Time,
    Size,
    /// A data rate as the bus analyses read it.
    Rate,
    /// A data rate as `spar-network` reads it, which knows fewer units.
    NetworkRate,
    Weight,
    Power,
}

impl Quantity {
    /// The units its readers know, with their factors.
    fn units(self) -> Vec<(&'static str, f64)> {
        let whole = |units: &[(&'static str, u64)]| {
            let units = units.iter();
            units.map(|&(name, factor)| (name, factor as f64)).collect()
        };
        match self {
            Quantity::Time => whole(TIME_UNIT_FACTORS),
            Quantity::Size => whole(SIZE_UNIT_FACTORS),
            Quantity::NetworkRate => whole(spar_network::extract::DATA_RATE_UNITS_BPS),
            Quantity::Rate => crate::bus_bandwidth::DATA_RATE_UNITS.to_vec(),
            Quantity::Weight => crate::weight_power::WEIGHT_UNITS.to_vec(),
            Quantity::Power => crate::weight_power::POWER_UNITS.to_vec(),
        }
    }

    /// The factor of `unit`, in any case. Only `MW` is not `mW`: a megawatt
    /// read as a milliwatt is wrong by a factor of 1,000,000,000.
    fn factor(self, unit: &str) -> Option<f64> {
        if self == Quantity::Power && unit.starts_with('M') {
            return None;
        }
        let units = self.units();
        let known = units.iter().find(|(n, _)| n.eq_ignore_ascii_case(unit))?;
        Some(known.1)
    }

    fn name(self) -> &'static str {
        match self {
            Quantity::Time => "a time",
            Quantity::Size => "a size",
            Quantity::Rate | Quantity::NetworkRate => "a data rate",
            Quantity::Weight => "a weight",
            Quantity::Power => "a power",
        }
    }
}

/// What the value of a property has to be.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    Quantity(Quantity),
    /// A whole number without a unit. The declared bounds, else `0` and none.
    Integer {
        min: i64,
        max: i64,
    },
    Real,
    Boolean,
    Text,
    /// One of these names.
    OneOf(Vec<&'static str>),
    /// Any single name: AADL leaves the list of names to the project.
    AnyName,
    /// A reference. AADL resolves it from where it is written; the readers of
    /// spar's own properties (`Allowed_Targets`, `Bottom_Half_Server`) look for
    /// the name `anywhere` in the model.
    Reference {
        anywhere: bool,
    },
    /// A record; spar has no table of its fields.
    Record,
    /// `[Fixed => <time range>; PerByte => <time range>;]`, or one time.
    TransferTime,
    ListOf(Box<Kind>),
    /// A range, or one value for both ends.
    RangeOf(Box<Kind>),
}

/// A name in either of the two spellings is in use.
const WEIGHTS: &[&str] = &["GrossWeight", "Weight", "WeightLimit", "Weight_Limit"];
const POWERS: &[&str] = &[
    "PowerBudget",
    "Power_Budget",
    "PowerCapacity",
    "Power_Capacity",
];
const TIMES: &[&str] = &[
    "Context_Switch_Time",
    "Inter_Processor_Overhead",
    "Interrupt_Overhead",
    "Poll_Segment_Time",
];

/// The kinds of the properties that analyses read and that
/// `standard_properties` does not list, or lists with another type:
/// `Spar_Power::Power_Budget` stands there as a `Time` but holds a power.
fn kind_not_listed(set: &str, name: &str) -> Option<Kind> {
    let set_is = |sets: &[&str]| sets.iter().any(|s| s.eq_ignore_ascii_case(set));
    let name_is = |names: &[&str]| names.iter().any(|n| n.eq_ignore_ascii_case(name));
    let quantity = |q| Some(Kind::Quantity(q));
    // The key of a property of a predeclared set or of spar's own is its name.
    if set_is(&["", "SEI", "Physical_Properties", "Weight_Properties"]) && name_is(WEIGHTS) {
        return quantity(Quantity::Weight);
    }
    if set_is(&["", "SEI", "Physical_Properties", "Spar_Power"]) && name_is(POWERS) {
        return quantity(Quantity::Power);
    }
    if set_is(&["", "SEI", "Communication_Properties"]) && name_is(&["Bandwidth"]) {
        return quantity(Quantity::Rate);
    }
    let timing = ["", "Timing_Properties", "Communication_Properties"];
    let own = ["SPAR_Properties", "Spar_Timing"];
    if set_is(&timing) && name_is(&["Transmission_Time"]) {
        return Some(Kind::TransferTime);
    }
    if (set_is(&timing) || set_is(&own)) && name_is(TIMES) {
        return quantity(Quantity::Time);
    }
    if set_is(&["", "Memory_Properties"]) && name_is(&["Memory_Size"]) {
        return quantity(Quantity::Size);
    }
    if set_is(&["", "AI_ML"]) {
        if name_is(&["Inference_Latency"]) {
            return Some(Kind::RangeOf(Box::new(Kind::Quantity(Quantity::Time))));
        }
        if name_is(&["Fallback_Latency", "Drift_Detection_Window"]) {
            return quantity(Quantity::Time);
        }
        if name_is(&["Confidence_Threshold"]) {
            return Some(Kind::Real);
        }
        if name_is(&["OOD_Detection_Enabled"]) {
            return Some(Kind::Boolean);
        }
        if name_is(&["Max_Batch_Size"]) {
            return Some(COUNT);
        }
    }
    None
}

/// The kinds a value of `set::name` may have. Empty if spar does not know the
/// type of the property. Two kinds only for a name without its set that two
/// sets declare.
fn kinds_of(set: &str, name: &str) -> Vec<Kind> {
    if let Some(kind) = kind_not_listed(set, name) {
        return vec![kind];
    }
    let declared = property_declarations(set, name).into_iter();
    let types: Vec<_> = declared
        .map(|p| Kind::from_type(p.property_set, p.type_description))
        .collect();
    if types.iter().any(Option::is_none) {
        return Vec::new();
    }
    let mut kinds: Vec<_> = types.into_iter().flatten().collect();
    kinds.dedup();
    kinds
}

const COUNT: Kind = Kind::Integer {
    min: 0,
    max: i64::MAX,
};

impl Kind {
    /// Read a type as `standard_properties` writes it. `None` for one that
    /// spar has no reader for: a `classifier`, or a list of a record.
    fn from_type(set: &str, ty: &'static str) -> Option<Kind> {
        if let Some(element) = ty.strip_prefix("list of ") {
            return Some(Kind::ListOf(Box::new(Kind::from_type(set, element)?)));
        }
        if let Some(bound) = ty.strip_prefix("range of ") {
            return Some(Kind::RangeOf(Box::new(Kind::from_type(set, bound)?)));
        }
        if let Some(names) = ty.strip_prefix("enumeration (") {
            let names = names.trim_end_matches(')').split(',');
            return Some(Kind::OneOf(names.map(str::trim).collect()));
        }
        if ty.starts_with("reference") {
            return Some(Kind::Reference {
                anywhere: set.starts_with("Spar_"),
            });
        }
        if ty.starts_with("record") {
            return Some(Kind::Record);
        }
        if ty.starts_with("Supported_") {
            return Some(Kind::AnyName);
        }
        let network = set.starts_with("Spar_");
        Some(match ty {
            "Time" | "aadlinteger units Time_Units" => Kind::Quantity(Quantity::Time),
            "Time_Range" => Kind::RangeOf(Box::new(Kind::Quantity(Quantity::Time))),
            "Size" | "aadlinteger units Size_Units" => Kind::Quantity(Quantity::Size),
            "Data_Rate" | "aadlinteger units Data_Rate_Units" if network => {
                Kind::Quantity(Quantity::NetworkRate)
            }
            "aadlinteger units Data_Rate_Units" => Kind::Quantity(Quantity::Rate),
            "Rate_Spec" => Kind::Record,
            "aadlinteger" => COUNT,
            "aadlreal" => Kind::Real,
            "aadlboolean" => Kind::Boolean,
            "aadlstring" => Kind::Text,
            _ => {
                let (min, max) = ty.strip_prefix("aadlinteger ")?.split_once("..")?;
                Kind::Integer {
                    min: min.trim().parse().ok()?,
                    max: match max.trim() {
                        "2**32" => 1 << 32,
                        "2**32-1" => (1 << 32) - 1,
                        max => max.parse().ok()?,
                    },
                }
            }
        })
    }

    fn expected(&self) -> String {
        match self {
            Kind::Quantity(q) => {
                let units: Vec<_> = q.units().iter().map(|(name, _)| *name).collect();
                let whole = if *q == Quantity::Size {
                    ", a whole number"
                } else {
                    ""
                };
                format!("{}{whole} with a unit ({})", q.name(), units.join(", "))
            }
            Kind::Integer { min, max } if *max == i64::MAX => {
                format!("a whole number from {min}, without a unit")
            }
            Kind::Integer { min, max } => {
                format!("a whole number from {min} to {max}, without a unit")
            }
            Kind::Real => "a number from 0, without a unit".to_string(),
            Kind::Boolean => "true or false".to_string(),
            Kind::Text => "a string".to_string(),
            Kind::OneOf(names) => format!("one of {}", names.join(", ")),
            Kind::AnyName => "a name".to_string(),
            Kind::Reference { .. } => "a reference to an element of the model".to_string(),
            Kind::Record => "a record".to_string(),
            Kind::TransferTime => format!(
                "a record [{FIXED} => <time range>; {PER_BYTE} => <time range>;], or {}",
                time_range().expected()
            ),
            Kind::ListOf(element) => format!("{}, or a list of them", element.expected()),
            Kind::RangeOf(bound) => format!("{}, or a range of them", bound.expected()),
        }
    }
}

// ── Whether a value is that ──────────────────────────────────────────

fn time_range() -> Kind {
    Kind::RangeOf(Box::new(Kind::Quantity(Quantity::Time)))
}

/// Why no reader of any of `kinds` can read `expr`; `None` if one can.
fn problem_with(
    expr: &PropertyExpr,
    kinds: &[Kind],
    instance: &SystemInstance,
    context: ComponentInstanceIdx,
) -> Option<String> {
    let mut problems = kinds.iter().map(|k| problem(expr, k, instance, context));
    let first = problems.next()??;
    problems.all(|p| p.is_some()).then_some(first)
}

fn problem(
    expr: &PropertyExpr,
    kind: &Kind,
    instance: &SystemInstance,
    context: ComponentInstanceIdx,
) -> Option<String> {
    let again = |e: &PropertyExpr, k: &Kind| problem(e, k, instance, context);
    let other = |what: &str| Some(format!("it is {what}"));
    match (kind, expr) {
        // What no kind can be.
        (_, PropertyExpr::BinaryOp { .. }) => {
            Some("it is arithmetic, which AADL does not have".to_string())
        }
        (_, PropertyExpr::Opaque(_)) => Some("it is not a property value".to_string()),
        (_, PropertyExpr::ValueRef(name)) => Some(format!("spar does not look up value ({name})")),
        (_, PropertyExpr::ComputedValue(name)) => {
            Some(format!("spar does not evaluate compute ({name})"))
        }
        // Instantiation has replaced the constants it knows, so this is none.
        (_, PropertyExpr::Enum(name)) if name.as_str().contains("::") => Some(format!(
            "no loaded property set gives a constant '{}' a value",
            name.as_str().trim_start_matches('-')
        )),

        (Kind::ListOf(k), PropertyExpr::List(items)) => items.iter().find_map(|i| again(i, k)),
        (Kind::ListOf(k), one) => again(one, k),
        (Kind::RangeOf(k), PropertyExpr::Range { min, max, delta }) => {
            let delta = delta.as_deref();
            again(min, k)
                .or_else(|| again(max, k))
                .or_else(|| ends_reversed(min, max, k))
                .or_else(|| delta.and_then(|d| again(d, k)))
        }
        (Kind::RangeOf(k), one) => again(one, k),
        (Kind::TransferTime, PropertyExpr::Record(fields)) => {
            let known = [FIXED, PER_BYTE];
            let named = |n: &str| {
                (fields.iter()).find(move |(name, _)| name.as_str().eq_ignore_ascii_case(n))
            };
            let extra = (fields.iter())
                .find(|(name, _)| !known.iter().any(|k| k.eq_ignore_ascii_case(name.as_str())));
            if let Some((name, _)) = extra {
                return Some(format!("it has a field '{name}'"));
            }
            known.iter().find_map(|&k| match named(k) {
                None => Some(format!("it has no field '{k}'")),
                Some((_, value)) => {
                    again(value, &time_range()).map(|p| format!("in its field '{k}', {p}"))
                }
            })
        }
        (Kind::TransferTime, one) => again(one, &time_range()),
        // `(reference (x))` for a single reference is read too.
        (Kind::Reference { .. }, PropertyExpr::List(items)) => {
            items.iter().find_map(|i| again(i, kind))
        }
        (Kind::Reference { anywhere }, PropertyExpr::ReferenceValue(path)) => {
            let found = names_an_element(instance, context, path)
                || (*anywhere && instance.resolve_dotted_path(path).is_some());
            (!found).then(|| {
                let from = component_path(instance, context).join("/");
                format!("there is no '{path}' in '{from}'")
            })
        }

        (Kind::Quantity(q), _) => match number(expr) {
            Some(n) => quantity_problem(*q, n),
            None => other(what_it_is(expr)),
        },
        (Kind::Integer { min, max }, PropertyExpr::Integer(v, None)) => {
            (v < min || v > max).then(|| "it is out of range".to_string())
        }
        (Kind::Real, PropertyExpr::Integer(..) | PropertyExpr::Real(..)) => {
            let n = number(expr)?;
            match n.unit {
                Some(unit) => Some(format!("it has the unit '{unit}'")),
                None => bad_number(n.value),
            }
        }
        (Kind::Integer { .. }, PropertyExpr::Integer(_, Some(unit))) => {
            Some(format!("it has the unit '{unit}'"))
        }
        (Kind::Boolean, PropertyExpr::Boolean(_))
        | (Kind::Text, PropertyExpr::StringLit(_))
        | (Kind::AnyName, PropertyExpr::Enum(_))
        | (Kind::Record, PropertyExpr::Record(_)) => None,
        // The readers of a name take it from a string too.
        (Kind::OneOf(names), PropertyExpr::Enum(_) | PropertyExpr::StringLit(_)) => {
            let name = match expr {
                PropertyExpr::Enum(name) => name.as_str(),
                PropertyExpr::StringLit(text) => text.trim(),
                _ => "",
            };
            let known = names.iter().any(|n| n.eq_ignore_ascii_case(name));
            (!known).then(|| format!("'{name}' is not one of its names"))
        }
        _ => other(what_it_is(expr)),
    }
}

/// A number as written.
struct Number<'a> {
    /// `None` if the digits do not make a number.
    value: Option<f64>,
    whole: bool,
    unit: Option<&'a str>,
}

fn number(expr: &PropertyExpr) -> Option<Number<'_>> {
    let (value, whole, unit) = match expr {
        PropertyExpr::Integer(v, unit) => (Some(*v as f64), true, unit.as_ref()),
        PropertyExpr::Real(v, unit) => (v.parse().ok(), false, unit.as_ref()),
        PropertyExpr::UnitValue(inner, unit) => {
            let inner = number(inner)?;
            (inner.value, inner.whole, Some(unit))
        }
        _ => return None,
    };
    let unit = unit.map(|u| u.as_str());
    Some(Number { value, whole, unit })
}

/// The lower end of a range has to be the lower one.
fn ends_reversed(min: &PropertyExpr, max: &PropertyExpr, kind: &Kind) -> Option<String> {
    let value = |e| {
        let n = number(e)?;
        let factor = match (kind, n.unit) {
            (Kind::Quantity(q), Some(unit)) => q.factor(unit)?,
            _ => 1.0,
        };
        Some(n.value? * factor)
    };
    (value(min)? > value(max)?).then(|| "its lower end is above its upper end".to_string())
}

fn bad_number(value: Option<f64>) -> Option<String> {
    match value {
        None => Some("spar cannot read its digits".to_string()),
        Some(v) if v < 0.0 => Some("it is negative".to_string()),
        Some(_) => None,
    }
}

fn quantity_problem(q: Quantity, n: Number) -> Option<String> {
    let Some(unit) = n.unit else {
        return Some("it has no unit".to_string());
    };
    let Some(factor) = q.factor(unit) else {
        return Some(format!("the unit '{unit}' is unknown"));
    };
    if q == Quantity::Size && !n.whole {
        return Some("it is not a whole number".to_string());
    }
    // Times and sizes are counted in picoseconds and bits, in 64 bits.
    let counted = matches!(q, Quantity::Time | Quantity::Size);
    let too_large = |v: f64| counted && v * factor >= u64::MAX as f64;
    bad_number(n.value).or_else(|| {
        let too_large = n.value.is_some_and(too_large);
        too_large.then(|| "it is too large".to_string())
    })
}

fn what_it_is(expr: &PropertyExpr) -> &'static str {
    match expr {
        PropertyExpr::Integer(..) => "a whole number",
        PropertyExpr::Real(..) => "a real number",
        PropertyExpr::UnitValue(..) => "a number with a unit",
        PropertyExpr::StringLit(_) => "a string",
        PropertyExpr::Boolean(_) => "true or false",
        PropertyExpr::Enum(_) => "a name",
        PropertyExpr::List(_) => "a list",
        PropertyExpr::Record(_) => "a record",
        PropertyExpr::Range { .. } => "a range",
        PropertyExpr::ClassifierValue(_) => "a classifier",
        PropertyExpr::ReferenceValue(_) => "a reference",
        PropertyExpr::ComputedValue(_)
        | PropertyExpr::ValueRef(_)
        | PropertyExpr::BinaryOp { .. }
        | PropertyExpr::Opaque(_) => "an expression",
    }
}

/// Whether `path` names a component below `context`, or a feature, connection,
/// flow or mode of one.
fn names_an_element(instance: &SystemInstance, context: ComponentInstanceIdx, path: &str) -> bool {
    if instance.resolve_reference(context, path).is_some() {
        return true;
    }
    let (owner, last) = match path.rsplit_once('.') {
        Some((owner, last)) => (instance.resolve_reference(context, owner), last.trim()),
        None => (Some(context), path.trim()),
    };
    let Some(owner) = owner else {
        return false;
    };
    let is = |name: &spar_hir_def::Name| name.as_str().eq_ignore_ascii_case(last);
    let component = instance.component(owner);
    let flows = &mut instance.end_to_end_flows.iter();
    component
        .features
        .iter()
        .any(|&i| is(&instance.features[i].name))
        || (component.connections.iter()).any(|&i| is(&instance.connections[i].name))
        || component
            .flows
            .iter()
            .any(|&i| is(&instance.flow_instances[i].name))
        || component
            .modes
            .iter()
            .any(|&i| is(&instance.mode_instances[i].name))
        || flows.any(|(_, f)| f.owner == owner && is(&f.name))
}

#[cfg(test)]
mod tests;
