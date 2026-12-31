//! Typed property accessors for analysis passes (STPA-REQ-015).
//!
//! All analysis passes must access property values through these functions
//! rather than parsing raw strings directly. This module consolidates the
//! duplicate helpers that were previously spread across scheduling, latency,
//! resource_budget, and arinc653 modules.
//!
//! Each accessor tries [`PropertyMap::get_typed`] first (returning a
//! [`PropertyExpr`]), falling back to [`PropertyMap::get`] with string
//! parsing when no typed expression is available.

use spar_hir_def::item_tree::PropertyExpr;
use spar_hir_def::properties::PropertyMap;
use spar_hir_def::property_value::{parse_size_value, parse_time_value, whole_number};

// ── Typed-value extraction helpers ────────────────────────────────────

/// Standard AADL time units and their conversion factors to picoseconds.
pub(crate) const TIME_UNIT_FACTORS: &[(&str, u64)] = &[
    ("ps", 1),
    ("ns", 1_000),
    ("us", 1_000_000),
    ("ms", 1_000_000_000),
    ("sec", 1_000_000_000_000),
    ("min", 60_000_000_000_000),
    ("hr", 3_600_000_000_000_000),
];

/// Standard AADL size units and their conversion factors to bits.
pub(crate) const SIZE_UNIT_FACTORS: &[(&str, u64)] = &[
    ("bits", 1),
    ("Bytes", 8),
    ("KByte", 8 * 1024),
    ("MByte", 8 * 1024 * 1024),
    ("GByte", 8 * 1024 * 1024 * 1024),
    ("TByte", 8 * 1024 * 1024 * 1024 * 1024),
];

/// Look up a unit name (case-insensitive) in a table and return its factor.
fn unit_factor(table: &[(&str, u64)], unit: &str) -> Option<u64> {
    table
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(unit))
        .map(|(_, f)| *f)
}

/// Extract a time value in picoseconds from a typed [`PropertyExpr`].
///
/// Handles `Integer(n, Some(unit))`, `Real(s, Some(unit))`, and
/// `UnitValue(inner, unit)` forms.
pub fn extract_time_ps(expr: &PropertyExpr) -> Option<u64> {
    match expr {
        PropertyExpr::Integer(val, Some(unit)) => {
            let factor = unit_factor(TIME_UNIT_FACTORS, unit.as_str())?;
            u64::try_from(*val).ok()?.checked_mul(factor)
        }
        PropertyExpr::Integer(val, None) => {
            // Bare integer -- assume picoseconds (AADL base unit for time).
            u64::try_from(*val).ok()
        }
        PropertyExpr::Real(s, Some(unit)) => {
            let v: f64 = s.parse().ok()?;
            let factor = unit_factor(TIME_UNIT_FACTORS, unit.as_str())?;
            whole_number(v * factor as f64)
        }
        PropertyExpr::UnitValue(inner, unit) => {
            let factor = unit_factor(TIME_UNIT_FACTORS, unit.as_str())?;
            match inner.as_ref() {
                PropertyExpr::Integer(val, _) => u64::try_from(*val).ok()?.checked_mul(factor),
                PropertyExpr::Real(s, _) => {
                    let v: f64 = s.parse().ok()?;
                    whole_number(v * factor as f64)
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// Extract a size value in bits from a typed [`PropertyExpr`].
pub fn extract_size_bits(expr: &PropertyExpr) -> Option<u64> {
    match expr {
        PropertyExpr::Integer(val, Some(unit)) => {
            let factor = unit_factor(SIZE_UNIT_FACTORS, unit.as_str())?;
            u64::try_from(*val).ok()?.checked_mul(factor)
        }
        PropertyExpr::Integer(val, None) => {
            // Bare integer -- assume bits (AADL base unit for size).
            u64::try_from(*val).ok()
        }
        PropertyExpr::UnitValue(inner, unit) => {
            let factor = unit_factor(SIZE_UNIT_FACTORS, unit.as_str())?;
            match inner.as_ref() {
                PropertyExpr::Integer(val, _) => u64::try_from(*val).ok()?.checked_mul(factor),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Extract a time range (min, max) in picoseconds from a typed [`PropertyExpr`].
///
/// Handles `Range { min, max, .. }` and single time values (returned as
/// identical min and max).
pub fn extract_time_range_ps(expr: &PropertyExpr) -> Option<(u64, u64)> {
    match expr {
        PropertyExpr::Range { min, max, .. } => {
            let min_ps = extract_time_ps(min)?;
            let max_ps = extract_time_ps(max)?;
            Some((min_ps, max_ps))
        }
        _ => {
            let val = extract_time_ps(expr)?;
            Some((val, val))
        }
    }
}

/// Extract a reference target string from a typed [`PropertyExpr::ReferenceValue`].
pub fn extract_typed_reference(expr: &PropertyExpr) -> Option<&str> {
    match expr {
        PropertyExpr::ReferenceValue(s) => {
            let s = s.trim();
            if s.is_empty() { None } else { Some(s) }
        }
        _ => None,
    }
}

/// Extract a boolean from a typed [`PropertyExpr`].
pub fn extract_bool(expr: &PropertyExpr) -> Option<bool> {
    match expr {
        PropertyExpr::Boolean(b) => Some(*b),
        _ => None,
    }
}

/// Extract a u64 integer from a typed [`PropertyExpr`].
pub fn extract_integer(expr: &PropertyExpr) -> Option<u64> {
    match expr {
        PropertyExpr::Integer(v, _) => {
            if *v >= 0 {
                Some(*v as u64)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Extract an f64 from a typed [`PropertyExpr`].
pub fn extract_real(expr: &PropertyExpr) -> Option<f64> {
    match expr {
        PropertyExpr::Real(s, _) => s.parse::<f64>().ok(),
        PropertyExpr::Integer(v, _) => Some(*v as f64),
        _ => None,
    }
}

/// Extract a string representation from a typed [`PropertyExpr`].
///
/// Works for `StringLit`, `Enum`, and falls through to `None` for
/// non-string-like expressions.
pub fn extract_string(expr: &PropertyExpr) -> Option<String> {
    match expr {
        PropertyExpr::StringLit(s) => Some(s.clone()),
        PropertyExpr::Enum(name) => Some(name.as_str().to_string()),
        _ => None,
    }
}

// ── Helper: try typed then fall back to string for a given set+name ───

/// Try `get_typed` for a property across qualified and unqualified names,
/// returning the first match.
fn get_typed_qualified<'a>(
    props: &'a PropertyMap,
    set: &str,
    name: &str,
) -> Option<&'a PropertyExpr> {
    props
        .get_typed(set, name)
        .or_else(|| props.get_typed("", name))
}

// ── Public accessor functions ─────────────────────────────────────────

/// Get a timing property value in picoseconds.
///
/// Looks up the property in the `Timing_Properties` set first, then
/// falls back to an unqualified lookup.  Tries typed access first.
pub fn get_timing_property(props: &PropertyMap, name: &str) -> Option<u64> {
    // Nothing is dispatched every 0 ms; `property_values` gives the error.
    let is_possible = |&ps: &u64| ps > 0 || !name.eq_ignore_ascii_case("Period");
    timing_property(props, name).filter(is_possible)
}

fn timing_property(props: &PropertyMap, name: &str) -> Option<u64> {
    // Typed path
    if let Some(expr) = get_typed_qualified(props, "Timing_Properties", name)
        && let Some(ps) = extract_time_ps(expr)
    {
        return Some(ps);
    }

    // String fallback
    let raw = props
        .get("Timing_Properties", name)
        .or_else(|| props.get("", name))?;
    parse_time_value(raw)
}

/// Get `Compute_Execution_Time` (worst-case from range) in picoseconds.
///
/// This property is typically a range (e.g., "1 ms .. 5 ms"). We take the
/// worst case (max). If it is a single value, we use that.
pub fn get_execution_time(props: &PropertyMap) -> Option<u64> {
    // Typed path
    if let Some(expr) = get_typed_qualified(props, "Timing_Properties", "Compute_Execution_Time")
        && let Some((_, max_ps)) = extract_time_range_ps(expr)
    {
        return Some(max_ps);
    }

    // String fallback
    let raw = props
        .get("Timing_Properties", "Compute_Execution_Time")
        .or_else(|| props.get("", "Compute_Execution_Time"))?;

    // Try range format: "min .. max"
    if let Some((_, max_str)) = raw.split_once("..") {
        return parse_time_value(max_str.trim());
    }

    // Single value
    parse_time_value(raw)
}

/// An end-to-end flow's declared latency budget.
///
/// `max_ps` is always present. `min_ps` is present only when the budget was
/// declared as a genuine RANGE: a scalar is read as an upper bound alone, not
/// as `min == max`, because the latter would make every within-budget flow a
/// below-minimum violation the moment a lower-bound check exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LatencyBudget {
    pub min_ps: Option<u64>,
    pub max_ps: u64,
}

/// Read a component's declared `Latency` budget (#455).
///
/// Three things the previous `get_timing_property(props, "Latency")` got wrong,
/// each on its own enough to make an over-budget flow silent:
///
/// - **Wrong property set.** `Latency` is a `Communication_Properties`
///   property (see `standard_properties.rs`). The old lookup searched
///   `Timing_Properties` and then the empty set, so the correctly qualified
///   spelling could never be found — only a bare `Latency` reached it.
///   `Timing_Properties` is still consulted afterwards, because existing models
///   and tests in this repo were written against the old lookup.
/// - **Scalar only.** The standard types `Latency` as `Time_Range`, and a range
///   is how a budget is written. `extract_time_ps` returns `None` for a range,
///   so `300 ns .. 250 us` read as "no budget declared".
/// - The third — that it is the OWNER component's property rather than the
///   flow's own `{ Latency => .. }` association — is not fixed here; the flow's
///   associations are dropped at instantiation and need a HIR change.
pub fn get_latency_budget(props: &PropertyMap) -> Option<LatencyBudget> {
    const SETS: [&str; 3] = ["Communication_Properties", "Timing_Properties", ""];

    // Typed path: distinguishes a declared Range from a scalar structurally.
    for set in SETS {
        if let Some(expr) = get_typed_qualified(props, set, "Latency") {
            match expr {
                PropertyExpr::Range { min, max, .. } => {
                    if let (Some(lo), Some(hi)) = (extract_time_ps(min), extract_time_ps(max)) {
                        return Some(LatencyBudget {
                            min_ps: Some(lo),
                            max_ps: hi,
                        });
                    }
                }
                other => {
                    if let Some(v) = extract_time_ps(other) {
                        return Some(LatencyBudget {
                            min_ps: None,
                            max_ps: v,
                        });
                    }
                }
            }
        }
    }

    // String fallback.
    let raw = SETS.iter().find_map(|set| props.get(set, "Latency"))?;
    if let Some((lo, hi)) = raw.split_once("..") {
        let lo = parse_time_value(lo.trim())?;
        let hi = parse_time_value(hi.trim())?;
        Some(LatencyBudget {
            min_ps: Some(lo),
            max_ps: hi,
        })
    } else {
        let v = parse_time_value(raw)?;
        Some(LatencyBudget {
            min_ps: None,
            max_ps: v,
        })
    }
}

/// Get `Compute_Execution_Time` as a (min, max) pair in picoseconds.
///
/// For a range "1 ms .. 5 ms", returns (1_000_000_000, 5_000_000_000).
/// For a single value "3 ms", returns (3_000_000_000, 3_000_000_000).
pub fn get_execution_time_range(props: &PropertyMap) -> Option<(u64, u64)> {
    // Typed path
    if let Some(expr) = get_typed_qualified(props, "Timing_Properties", "Compute_Execution_Time")
        && let Some(range) = extract_time_range_ps(expr)
    {
        return Some(range);
    }

    // String fallback
    let raw = props
        .get("Timing_Properties", "Compute_Execution_Time")
        .or_else(|| props.get("", "Compute_Execution_Time"))?;

    if let Some((min_str, max_str)) = raw.split_once("..") {
        let min_ps = parse_time_value(min_str.trim())?;
        let max_ps = parse_time_value(max_str.trim())?;
        Some((min_ps, max_ps))
    } else {
        let val = parse_time_value(raw)?;
        Some((val, val))
    }
}

/// Get execution time in picoseconds, also checking the `Execution_Time`
/// property name (used by ARINC 653 virtual processors).
///
/// Checks `Execution_Time` first, then falls back to `Compute_Execution_Time`.
/// Handles range format "min .. max" by taking the worst case.
pub fn get_execution_time_or_exec(props: &PropertyMap) -> Option<u64> {
    // Typed path: try Execution_Time then Compute_Execution_Time
    let typed = get_typed_qualified(props, "Timing_Properties", "Execution_Time")
        .or_else(|| get_typed_qualified(props, "Timing_Properties", "Compute_Execution_Time"));
    if let Some(expr) = typed
        && let Some((_, max_ps)) = extract_time_range_ps(expr)
    {
        return Some(max_ps);
    }

    // String fallback
    let raw = props
        .get("Timing_Properties", "Execution_Time")
        .or_else(|| props.get("", "Execution_Time"))
        .or_else(|| props.get("Timing_Properties", "Compute_Execution_Time"))
        .or_else(|| props.get("", "Compute_Execution_Time"))?;

    // Try range format: "min .. max"
    if let Some((_, max_str)) = raw.split_once("..") {
        return parse_time_value(max_str.trim());
    }

    // Single value
    parse_time_value(raw)
}

/// Get processor binding reference name from `Actual_Processor_Binding`.
pub fn get_processor_binding(props: &PropertyMap) -> Option<String> {
    // Typed path
    if let Some(expr) =
        get_typed_qualified(props, "Deployment_Properties", "Actual_Processor_Binding")
        && let Some(target) = extract_typed_reference(expr)
    {
        return Some(target.to_string());
    }

    // String fallback
    let raw = props
        .get("Deployment_Properties", "Actual_Processor_Binding")
        .or_else(|| props.get("", "Actual_Processor_Binding"))?;

    extract_reference_target(raw).map(|s| s.to_string())
}

/// Get a memory/size property in bits.
///
/// Looks up the property in the `Memory_Properties` set first, then
/// falls back to an unqualified lookup.
pub fn get_size_property(props: &PropertyMap, name: &str) -> Option<u64> {
    // Typed path
    if let Some(expr) = get_typed_qualified(props, "Memory_Properties", name)
        && let Some(bits) = extract_size_bits(expr)
    {
        return Some(bits);
    }

    // String fallback
    let raw = props
        .get("Memory_Properties", name)
        .or_else(|| props.get("", name))?;
    parse_size_value(raw)
}

/// Get memory binding reference name from `Actual_Memory_Binding`.
pub fn get_memory_binding(props: &PropertyMap) -> Option<String> {
    // Typed path
    if let Some(expr) = get_typed_qualified(props, "Deployment_Properties", "Actual_Memory_Binding")
        && let Some(target) = extract_typed_reference(expr)
    {
        return Some(target.to_string());
    }

    // String fallback
    let raw = props
        .get("Deployment_Properties", "Actual_Memory_Binding")
        .or_else(|| props.get("", "Actual_Memory_Binding"))?;
    extract_reference_target(raw).map(|s| s.to_string())
}

/// Extract the target name from a `reference(name)` or `(reference(name))` string.
///
/// Returns `None` if the string does not match the expected format or the
/// target name is empty.
pub fn extract_reference_target(val: &str) -> Option<&str> {
    let trimmed = val.trim();
    if let Some(start) = trimmed.to_ascii_lowercase().find("reference") {
        let after_ref = &trimmed[start + "reference".len()..];
        if let Some(paren_start) = after_ref.find('(') {
            let inner = &after_ref[paren_start + 1..];
            if let Some(paren_end) = inner.find(')') {
                let target = inner[..paren_end].trim();
                if !target.is_empty() {
                    return Some(target);
                }
            }
        }
    }
    None
}

// ── Spar_Timing property accessors (IRQ-aware RTA, v0.7.0) ──────────

const SPAR_TIMING: &str = "Spar_Timing";

/// Get `Spar_Timing::ISR_Priority` as an integer (higher = more important).
pub fn get_isr_priority(props: &PropertyMap) -> Option<u64> {
    // Typed path
    if let Some(expr) = get_typed_qualified(props, SPAR_TIMING, "ISR_Priority")
        && let Some(v) = extract_integer(expr)
    {
        return Some(v);
    }

    // String fallback
    let raw = props
        .get(SPAR_TIMING, "ISR_Priority")
        .or_else(|| props.get("", "ISR_Priority"))?;
    raw.trim().parse::<u64>().ok()
}

/// Get `Spar_Timing::ISR_Execution_Time` as a (BCET, WCET) range in picoseconds.
pub fn get_isr_execution_time_range(props: &PropertyMap) -> Option<(u64, u64)> {
    // Typed path
    if let Some(expr) = get_typed_qualified(props, SPAR_TIMING, "ISR_Execution_Time")
        && let Some(range) = extract_time_range_ps(expr)
    {
        return Some(range);
    }

    // String fallback
    let raw = props
        .get(SPAR_TIMING, "ISR_Execution_Time")
        .or_else(|| props.get("", "ISR_Execution_Time"))?;

    if let Some((min_str, max_str)) = raw.split_once("..") {
        let min_ps = parse_time_value(min_str.trim())?;
        let max_ps = parse_time_value(max_str.trim())?;
        Some((min_ps, max_ps))
    } else {
        let val = parse_time_value(raw)?;
        Some((val, val))
    }
}

/// Get `Spar_Timing::Interrupt_Latency_Bound` in picoseconds.
///
/// This is a processor-level property bounding HW+kernel IRQ dispatch.
pub fn get_interrupt_latency_bound(props: &PropertyMap) -> Option<u64> {
    // Typed path
    if let Some(expr) = get_typed_qualified(props, SPAR_TIMING, "Interrupt_Latency_Bound")
        && let Some(ps) = extract_time_ps(expr)
    {
        return Some(ps);
    }

    // String fallback
    let raw = props
        .get(SPAR_TIMING, "Interrupt_Latency_Bound")
        .or_else(|| props.get("", "Interrupt_Latency_Bound"))?;
    parse_time_value(raw)
}

/// Get `Spar_Timing::Interrupt_Overhead` in picoseconds.
///
/// Per-firing fixed cost the kernel/hardware pays each time an ISR
/// fires — vector dispatch, ISR-context save/restore, EOI ack. Used
/// by RTA to inflate an ISR's effective WCET by exactly 1× this
/// value per firing (contrast with `Context_Switch_Time` which is
/// applied 2× per task dispatch — preempt + resume).
///
/// Looks up in `Spar_Timing` first, then falls back to legacy
/// `SPAR_Properties` and unqualified for compatibility with the
/// v0.8.x advisory pattern in scheduling.rs.
pub fn get_interrupt_overhead(props: &PropertyMap) -> Option<u64> {
    // Typed path: Spar_Timing
    if let Some(expr) = get_typed_qualified(props, SPAR_TIMING, "Interrupt_Overhead")
        && let Some(ps) = extract_time_ps(expr)
    {
        return Some(ps);
    }
    // Typed path: legacy SPAR_Properties
    if let Some(expr) = get_typed_qualified(props, "SPAR_Properties", "Interrupt_Overhead")
        && let Some(ps) = extract_time_ps(expr)
    {
        return Some(ps);
    }

    // String fallback
    let raw = props
        .get(SPAR_TIMING, "Interrupt_Overhead")
        .or_else(|| props.get("SPAR_Properties", "Interrupt_Overhead"))
        .or_else(|| props.get("", "Interrupt_Overhead"))?;
    parse_time_value(raw)
}

/// Get `Spar_Timing::Bottom_Half_Server` reference name.
pub fn get_bottom_half_server(props: &PropertyMap) -> Option<String> {
    // Typed path
    if let Some(expr) = get_typed_qualified(props, SPAR_TIMING, "Bottom_Half_Server")
        && let Some(target) = extract_typed_reference(expr)
    {
        return Some(target.to_string());
    }

    // String fallback
    let raw = props
        .get(SPAR_TIMING, "Bottom_Half_Server")
        .or_else(|| props.get("", "Bottom_Half_Server"))?;
    extract_reference_target(raw).map(|s| s.to_string())
}

/// Get `Timing_Properties::Dispatch_Jitter` in picoseconds.
///
/// Note: Dispatch_Jitter lives under `Timing_Properties`, not `Spar_Timing`.
pub fn get_dispatch_jitter(props: &PropertyMap) -> Option<u64> {
    get_timing_property(props, "Dispatch_Jitter")
}

/// AS5506D §5.4.4 `Thread_Properties::Locking_Protocol` enumeration.
///
/// Drives the PIP/PCP blocking-term selection in the v0.7.1
/// hierarchical RTA. `StopForLock` and `None` opt out of blocking
/// analysis (treated as no blocking term).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockingProtocol {
    /// `Priority_Inheritance_Protocol` — Sha-Rajkumar-Lehoczky 1990.
    Pip,
    /// `Priority_Ceiling_Protocol` — Sha-Rajkumar-Lehoczky 1990.
    Pcp,
    /// `Stop_For_Lock` — coarse stop-the-world lock; no inheritance.
    StopForLock,
    /// `None` — no shared resources / no blocking term.
    None,
}

/// Get `Thread_Properties::Locking_Protocol`.
///
/// Returns `None` when the property is not set; otherwise returns
/// `Some(LockingProtocol)` parsed from the enum value (case-insensitive).
/// An unrecognised string returns `None`.
pub fn get_locking_protocol(props: &PropertyMap) -> Option<LockingProtocol> {
    // Typed path
    let typed_str = get_typed_qualified(props, "Thread_Properties", "Locking_Protocol")
        .and_then(extract_string);
    let raw_str = typed_str.or_else(|| {
        props
            .get("Thread_Properties", "Locking_Protocol")
            .or_else(|| props.get("", "Locking_Protocol"))
            .map(|s| s.trim().to_string())
    })?;
    parse_locking_protocol(&raw_str)
}

/// Parse a `Locking_Protocol` enum string (case-insensitive).
fn parse_locking_protocol(s: &str) -> Option<LockingProtocol> {
    match s.trim().to_ascii_lowercase().as_str() {
        "priority_inheritance_protocol" => Some(LockingProtocol::Pip),
        "priority_ceiling_protocol" => Some(LockingProtocol::Pcp),
        "stop_for_lock" => Some(LockingProtocol::StopForLock),
        "none" => Some(LockingProtocol::None),
        _ => None,
    }
}

/// Get `Spar_Timing::Critical_Section_Blocking` in picoseconds.
///
/// User-supplied bound on how long a higher-priority task can be
/// blocked by lower-priority tasks holding shared resources, under
/// the configured `Thread_Properties::Locking_Protocol` (PIP/PCP).
/// When absent, the v0.7.1 RTA treats the blocking term as 0.
pub fn get_critical_section_blocking(props: &PropertyMap) -> Option<u64> {
    // Typed path
    if let Some(expr) = get_typed_qualified(props, SPAR_TIMING, "Critical_Section_Blocking")
        && let Some(ps) = extract_time_ps(expr)
    {
        return Some(ps);
    }

    // String fallback
    let raw = props
        .get(SPAR_TIMING, "Critical_Section_Blocking")
        .or_else(|| props.get("", "Critical_Section_Blocking"))?;
    parse_time_value(raw)
}

/// Get `Thread_Properties::Dispatch_Protocol` as a string (e.g. "Sporadic", "Periodic").
///
/// Falls back to `Timing_Properties::Dispatch_Protocol` for legacy models.
pub fn get_dispatch_protocol(props: &PropertyMap) -> Option<String> {
    // Typed path: Thread_Properties first
    if let Some(expr) = get_typed_qualified(props, "Thread_Properties", "Dispatch_Protocol")
        && let Some(s) = extract_string(expr)
    {
        return Some(s);
    }
    // Legacy typed path: Timing_Properties
    if let Some(expr) = get_typed_qualified(props, "Timing_Properties", "Dispatch_Protocol")
        && let Some(s) = extract_string(expr)
    {
        return Some(s);
    }

    // String fallback
    props
        .get("Thread_Properties", "Dispatch_Protocol")
        .or_else(|| props.get("Timing_Properties", "Dispatch_Protocol"))
        .or_else(|| props.get("", "Dispatch_Protocol"))
        .map(|s| s.trim().to_string())
}

/// Get `Thread_Properties::Priority` (a larger value is a higher priority).
///
/// `Priority` is declared in the predeclared `Thread_Properties` set (osate2
/// @ 87468992ee0d4c4cc856a72bd542899953f088f3, `Thread_Properties.aadl`
/// line 44), so the qualified name is read first (#529).
///
/// `Deployment_Properties::Priority` is NOT a predeclared AADL 2 property
/// (`Deployment_Properties` declares only `Priority_Map` and
/// `Priority_Range`). It is a non-standard legacy spelling that spar has
/// always read, and is still accepted so existing models keep their
/// priorities. The bare `Priority` is read last, as for every accessor here.
pub fn get_priority(props: &PropertyMap) -> Option<u64> {
    // Typed path, in the same precedence as the string fallback below.
    if let Some(expr) = props
        .get_typed("Thread_Properties", "Priority")
        .or_else(|| props.get_typed("Deployment_Properties", "Priority"))
        .or_else(|| props.get_typed("", "Priority"))
        && let Some(v) = extract_integer(expr)
    {
        return Some(v);
    }

    // String fallback
    props
        .get("Thread_Properties", "Priority")
        .or_else(|| props.get("Deployment_Properties", "Priority"))
        .or_else(|| props.get("", "Priority"))?
        .trim()
        .parse::<u64>()
        .ok()
}

// ── AI_ML property accessors ───────────────────────────────────────

const AI_ML: &str = "AI_ML";

/// Get `AI_ML::Inference_Latency` as a (min, max) range in picoseconds.
///
/// Handles range format "20 ms .. 60 ms" and single values.
pub fn get_inference_latency_range(props: &PropertyMap) -> Option<(u64, u64)> {
    // Typed path
    if let Some(expr) = get_typed_qualified(props, AI_ML, "Inference_Latency")
        && let Some(range) = extract_time_range_ps(expr)
    {
        return Some(range);
    }

    // String fallback
    let raw = props
        .get(AI_ML, "Inference_Latency")
        .or_else(|| props.get("", "Inference_Latency"))?;
    if let Some((min_str, max_str)) = raw.split_once("..") {
        let min_ps = parse_time_value(min_str.trim())?;
        let max_ps = parse_time_value(max_str.trim())?;
        Some((min_ps, max_ps))
    } else {
        let val = parse_time_value(raw)?;
        Some((val, val))
    }
}

/// Get `AI_ML::Fallback_Latency` in picoseconds.
pub fn get_fallback_latency(props: &PropertyMap) -> Option<u64> {
    // Typed path
    if let Some(expr) = get_typed_qualified(props, AI_ML, "Fallback_Latency")
        && let Some(ps) = extract_time_ps(expr)
    {
        return Some(ps);
    }

    // String fallback
    let raw = props
        .get(AI_ML, "Fallback_Latency")
        .or_else(|| props.get("", "Fallback_Latency"))?;
    parse_time_value(raw)
}

/// Get `AI_ML::Confidence_Threshold` as f64 (0.0-1.0).
pub fn get_confidence_threshold(props: &PropertyMap) -> Option<f64> {
    // Typed path
    if let Some(expr) = get_typed_qualified(props, AI_ML, "Confidence_Threshold")
        && let Some(v) = extract_real(expr)
    {
        return Some(v);
    }

    // String fallback
    let raw = props
        .get(AI_ML, "Confidence_Threshold")
        .or_else(|| props.get("", "Confidence_Threshold"))?;
    raw.trim().parse::<f64>().ok()
}

/// Get a string AI_ML property (Inference_Mode, Fallback_Strategy, OOD_Detection_Method, etc.).
pub fn get_ai_ml_string(props: &PropertyMap, name: &str) -> Option<String> {
    // Typed path
    if let Some(expr) = get_typed_qualified(props, AI_ML, name)
        && let Some(s) = extract_string(expr)
    {
        return Some(s);
    }

    // String fallback
    props
        .get(AI_ML, name)
        .or_else(|| props.get("", name))
        .map(|s| s.to_string())
}

/// Get `AI_ML::OOD_Detection_Enabled` as bool.
pub fn get_ai_ml_bool(props: &PropertyMap, name: &str) -> Option<bool> {
    // Typed path
    if let Some(expr) = get_typed_qualified(props, AI_ML, name)
        && let Some(b) = extract_bool(expr)
    {
        return Some(b);
    }

    // String fallback
    let raw = props.get(AI_ML, name).or_else(|| props.get("", name))?;
    match raw.trim().to_lowercase().as_str() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// Get `AI_ML::Max_Batch_Size` as integer.
pub fn get_ai_ml_integer(props: &PropertyMap, name: &str) -> Option<u64> {
    // Typed path
    if let Some(expr) = get_typed_qualified(props, AI_ML, name)
        && let Some(v) = extract_integer(expr)
    {
        return Some(v);
    }

    // String fallback
    let raw = props.get(AI_ML, name).or_else(|| props.get("", name))?;
    raw.trim().parse::<u64>().ok()
}

/// Get `AI_ML::Drift_Detection_Window` in picoseconds.
pub fn get_drift_detection_window(props: &PropertyMap) -> Option<u64> {
    // Typed path
    if let Some(expr) = get_typed_qualified(props, AI_ML, "Drift_Detection_Window")
        && let Some(ps) = extract_time_ps(expr)
    {
        return Some(ps);
    }

    // String fallback
    let raw = props
        .get(AI_ML, "Drift_Detection_Window")
        .or_else(|| props.get("", "Drift_Detection_Window"))?;
    parse_time_value(raw)
}

/// Check whether a component has any AI_ML property set, indicating it is an AI/ML component.
pub fn is_ai_ml_component(props: &PropertyMap) -> bool {
    get_inference_latency_range(props).is_some()
        || get_ai_ml_string(props, "Model_Version").is_some()
        || get_ai_ml_string(props, "Inference_Mode").is_some()
        || get_confidence_threshold(props).is_some()
        || get_ai_ml_string(props, "Fallback_Strategy").is_some()
        || get_ai_ml_string(props, "Model_Format").is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use spar_hir_def::item_tree::PropertyExpr;
    use spar_hir_def::name::{Name, PropertyRef};
    use spar_hir_def::properties::PropertyValue;

    fn make_props(entries: &[(&str, &str, &str)]) -> PropertyMap {
        let mut props = PropertyMap::new();
        for &(set, name, value) in entries {
            props.add(PropertyValue {
                name: PropertyRef {
                    property_set: if set.is_empty() {
                        None
                    } else {
                        Some(Name::new(set))
                    },
                    property_name: Name::new(name),
                },
                value: value.to_string(),
                typed_expr: None,
                is_append: false,
            });
        }
        props
    }

    /// The scalar-vs-range distinction is the whole reason `LatencyBudget`
    /// exists. Nothing consumes `min_ps` yet — the minimum is deliberately not
    /// enforced while `best_case_ps` is a sum of WCETs — so at the analysis
    /// level a scalar that set `min == max` is UNOBSERVABLE, and that mutant
    /// survived the latency suite. It is pinned here, at the accessor, because
    /// a future minimum check is only correct if a scalar stays an upper bound:
    /// read as `min == max`, every within-budget flow would breach its minimum.
    #[test]
    fn a_scalar_latency_budget_is_an_upper_bound_only() {
        let b = get_latency_budget(&make_props(&[("Timing_Properties", "Latency", "10 ms")]))
            .expect("scalar budget must be read");
        assert_eq!(
            b,
            LatencyBudget {
                min_ps: None,
                max_ps: 10_000_000_000
            }
        );
    }

    #[test]
    fn a_range_latency_budget_carries_both_ends() {
        let b = get_latency_budget(&make_props(&[("", "Latency", "300 ns .. 250 us")]))
            .expect("range budget must be read — this is #455's own declaration");
        assert_eq!(
            b,
            LatencyBudget {
                min_ps: Some(300_000),
                max_ps: 250_000_000
            }
        );
    }

    #[test]
    fn the_standard_property_set_wins_over_the_legacy_one() {
        // `Communication_Properties` is where the standard puts `Latency`; it
        // is searched first, so a model carrying both reads the standard one.
        let b = get_latency_budget(&make_props(&[
            ("Timing_Properties", "Latency", "99 ms"),
            ("Communication_Properties", "Latency", "5 ms"),
        ]))
        .expect("budget must be read");
        assert_eq!(b.max_ps, 5_000_000_000);
    }

    #[test]
    fn no_latency_property_is_no_budget() {
        assert_eq!(
            get_latency_budget(&make_props(&[("", "Period", "10 ms")])),
            None
        );
    }

    /// Build a PropertyMap with a typed expression AND a raw string value.
    fn make_typed_props(set: &str, name: &str, value: &str, expr: PropertyExpr) -> PropertyMap {
        let mut props = PropertyMap::new();
        props.add(PropertyValue {
            name: PropertyRef {
                property_set: if set.is_empty() {
                    None
                } else {
                    Some(Name::new(set))
                },
                property_name: Name::new(name),
            },
            value: value.to_string(),
            typed_expr: Some(expr),
            is_append: false,
        });
        props
    }

    // ── get_timing_property ─────────────────────────────────────

    #[test]
    fn timing_property_parses_ms() {
        let props = make_props(&[("Timing_Properties", "Period", "10 ms")]);
        assert_eq!(get_timing_property(&props, "Period"), Some(10_000_000_000));
    }

    #[test]
    fn timing_property_parses_sec() {
        let props = make_props(&[("Timing_Properties", "Period", "1 sec")]);
        assert_eq!(
            get_timing_property(&props, "Period"),
            Some(1_000_000_000_000)
        );
    }

    #[test]
    fn timing_property_parses_us() {
        let props = make_props(&[("Timing_Properties", "Deadline", "500 us")]);
        assert_eq!(get_timing_property(&props, "Deadline"), Some(500_000_000));
    }

    #[test]
    fn timing_property_unqualified_fallback() {
        let props = make_props(&[("", "Period", "20 ms")]);
        assert_eq!(get_timing_property(&props, "Period"), Some(20_000_000_000));
    }

    #[test]
    fn timing_property_missing_returns_none() {
        let props = PropertyMap::new();
        assert_eq!(get_timing_property(&props, "Period"), None);
    }

    // ── get_execution_time ──────────────────────────────────────

    #[test]
    fn execution_time_single_value() {
        let props = make_props(&[("Timing_Properties", "Compute_Execution_Time", "5 ms")]);
        assert_eq!(get_execution_time(&props), Some(5_000_000_000));
    }

    #[test]
    fn execution_time_range_uses_worst_case() {
        let props = make_props(&[(
            "Timing_Properties",
            "Compute_Execution_Time",
            "1 ms .. 5 ms",
        )]);
        assert_eq!(get_execution_time(&props), Some(5_000_000_000));
    }

    #[test]
    fn execution_time_missing_returns_none() {
        let props = PropertyMap::new();
        assert_eq!(get_execution_time(&props), None);
    }

    // ── get_execution_time_range ────────────────────────────────

    #[test]
    fn execution_time_range_parses_range() {
        let props = make_props(&[(
            "Timing_Properties",
            "Compute_Execution_Time",
            "1 ms .. 5 ms",
        )]);
        assert_eq!(
            get_execution_time_range(&props),
            Some((1_000_000_000, 5_000_000_000))
        );
    }

    #[test]
    fn execution_time_range_single_value() {
        let props = make_props(&[("Timing_Properties", "Compute_Execution_Time", "3 ms")]);
        assert_eq!(
            get_execution_time_range(&props),
            Some((3_000_000_000, 3_000_000_000))
        );
    }

    #[test]
    fn execution_time_range_missing() {
        let props = PropertyMap::new();
        assert_eq!(get_execution_time_range(&props), None);
    }

    // ── get_execution_time_or_exec ──────────────────────────────

    #[test]
    fn execution_time_or_exec_uses_execution_time() {
        let props = make_props(&[("Timing_Properties", "Execution_Time", "20 ms")]);
        assert_eq!(get_execution_time_or_exec(&props), Some(20_000_000_000));
    }

    #[test]
    fn execution_time_or_exec_falls_back_to_compute() {
        let props = make_props(&[("Timing_Properties", "Compute_Execution_Time", "3 ms")]);
        assert_eq!(get_execution_time_or_exec(&props), Some(3_000_000_000));
    }

    #[test]
    fn execution_time_or_exec_range() {
        let props = make_props(&[("Timing_Properties", "Execution_Time", "10 ms .. 30 ms")]);
        assert_eq!(get_execution_time_or_exec(&props), Some(30_000_000_000));
    }

    // ── get_processor_binding ───────────────────────────────────

    #[test]
    fn processor_binding_reference_format() {
        let props = make_props(&[(
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        )]);
        assert_eq!(get_processor_binding(&props), Some("cpu1".to_string()));
    }

    #[test]
    fn processor_binding_missing_returns_none() {
        let props = PropertyMap::new();
        assert_eq!(get_processor_binding(&props), None);
    }

    // ── get_size_property ───────────────────────────────────────

    #[test]
    fn size_property_parses_kbyte() {
        let props = make_props(&[("Memory_Properties", "Memory_Size", "256 KByte")]);
        assert_eq!(
            get_size_property(&props, "Memory_Size"),
            Some(256 * 8 * 1024)
        );
    }

    #[test]
    fn size_property_parses_mbyte() {
        let props = make_props(&[("Memory_Properties", "Memory_Size", "1 MByte")]);
        assert_eq!(
            get_size_property(&props, "Memory_Size"),
            Some(8 * 1024 * 1024)
        );
    }

    #[test]
    fn size_property_unqualified_fallback() {
        let props = make_props(&[("", "Source_Code_Size", "100 KByte")]);
        assert_eq!(
            get_size_property(&props, "Source_Code_Size"),
            Some(100 * 8 * 1024)
        );
    }

    #[test]
    fn size_property_missing_returns_none() {
        let props = PropertyMap::new();
        assert_eq!(get_size_property(&props, "Memory_Size"), None);
    }

    // ── get_memory_binding ──────────────────────────────────────

    #[test]
    fn memory_binding_reference_format() {
        let props = make_props(&[(
            "Deployment_Properties",
            "Actual_Memory_Binding",
            "reference (ram)",
        )]);
        assert_eq!(get_memory_binding(&props), Some("ram".to_string()));
    }

    #[test]
    fn memory_binding_missing_returns_none() {
        let props = PropertyMap::new();
        assert_eq!(get_memory_binding(&props), None);
    }

    // ── extract_reference_target ────────────────────────────────

    #[test]
    fn reference_target_standard_format() {
        assert_eq!(extract_reference_target("reference (cpu1)"), Some("cpu1"));
    }

    #[test]
    fn reference_target_nested_parens() {
        assert_eq!(
            extract_reference_target("(reference (myproc))"),
            Some("myproc")
        );
    }

    #[test]
    fn reference_target_no_reference_keyword() {
        assert_eq!(extract_reference_target("just a string"), None);
    }

    #[test]
    fn reference_target_empty_parens() {
        assert_eq!(extract_reference_target("reference ()"), None);
    }

    #[test]
    fn reference_target_no_closing_paren() {
        assert_eq!(extract_reference_target("reference (cpu"), None);
    }

    #[test]
    fn reference_target_no_opening_paren() {
        assert_eq!(extract_reference_target("reference cpu)"), None);
    }

    #[test]
    fn reference_target_whitespace_handling() {
        assert_eq!(
            extract_reference_target("  reference (  cpu1  )  "),
            Some("cpu1")
        );
    }

    // ── Typed extraction helper tests ──────────────────────────

    #[test]
    fn extract_time_ps_integer_with_unit() {
        let expr = PropertyExpr::Integer(10, Some(Name::new("ms")));
        assert_eq!(extract_time_ps(&expr), Some(10_000_000_000));
    }

    #[test]
    fn extract_time_ps_integer_sec() {
        let expr = PropertyExpr::Integer(2, Some(Name::new("sec")));
        assert_eq!(extract_time_ps(&expr), Some(2_000_000_000_000));
    }

    #[test]
    fn extract_time_ps_real_with_unit() {
        let expr = PropertyExpr::Real("1.5".to_string(), Some(Name::new("ms")));
        assert_eq!(extract_time_ps(&expr), Some(1_500_000_000));
    }

    #[test]
    fn extract_time_ps_unit_value() {
        let inner = PropertyExpr::Integer(500, None);
        let expr = PropertyExpr::UnitValue(Box::new(inner), Name::new("us"));
        assert_eq!(extract_time_ps(&expr), Some(500_000_000));
    }

    #[test]
    fn extract_time_ps_bare_integer() {
        let expr = PropertyExpr::Integer(42, None);
        assert_eq!(extract_time_ps(&expr), Some(42));
    }

    #[test]
    fn extract_time_ps_unknown_unit_returns_none() {
        let expr = PropertyExpr::Integer(10, Some(Name::new("furlongs")));
        assert_eq!(extract_time_ps(&expr), None);
    }

    #[test]
    fn extract_size_bits_integer_kbyte() {
        let expr = PropertyExpr::Integer(256, Some(Name::new("KByte")));
        assert_eq!(extract_size_bits(&expr), Some(256 * 8 * 1024));
    }

    #[test]
    fn extract_size_bits_unit_value_bytes() {
        let inner = PropertyExpr::Integer(100, None);
        let expr = PropertyExpr::UnitValue(Box::new(inner), Name::new("Bytes"));
        assert_eq!(extract_size_bits(&expr), Some(800));
    }

    #[test]
    fn extract_time_range_ps_range_expr() {
        let min = PropertyExpr::Integer(1, Some(Name::new("ms")));
        let max = PropertyExpr::Integer(5, Some(Name::new("ms")));
        let expr = PropertyExpr::Range {
            min: Box::new(min),
            max: Box::new(max),
            delta: None,
        };
        assert_eq!(
            extract_time_range_ps(&expr),
            Some((1_000_000_000, 5_000_000_000))
        );
    }

    #[test]
    fn extract_time_range_ps_single_value() {
        let expr = PropertyExpr::Integer(3, Some(Name::new("ms")));
        assert_eq!(
            extract_time_range_ps(&expr),
            Some((3_000_000_000, 3_000_000_000))
        );
    }

    #[test]
    fn extract_typed_reference_value() {
        let expr = PropertyExpr::ReferenceValue("cpu1".to_string());
        assert_eq!(extract_typed_reference(&expr), Some("cpu1"));
    }

    #[test]
    fn extract_typed_reference_empty() {
        let expr = PropertyExpr::ReferenceValue("".to_string());
        assert_eq!(extract_typed_reference(&expr), None);
    }

    #[test]
    fn extract_bool_true() {
        assert_eq!(extract_bool(&PropertyExpr::Boolean(true)), Some(true));
    }

    #[test]
    fn extract_bool_false() {
        assert_eq!(extract_bool(&PropertyExpr::Boolean(false)), Some(false));
    }

    #[test]
    fn extract_bool_non_boolean() {
        assert_eq!(extract_bool(&PropertyExpr::Integer(1, None)), None);
    }

    #[test]
    fn extract_integer_positive() {
        assert_eq!(extract_integer(&PropertyExpr::Integer(42, None)), Some(42));
    }

    #[test]
    fn extract_real_from_real() {
        assert_eq!(
            extract_real(&PropertyExpr::Real("1.5".to_string(), None)),
            Some(1.5)
        );
    }

    #[test]
    fn extract_real_from_integer() {
        assert_eq!(extract_real(&PropertyExpr::Integer(7, None)), Some(7.0));
    }

    #[test]
    fn extract_string_from_string_lit() {
        assert_eq!(
            extract_string(&PropertyExpr::StringLit("hello".to_string())),
            Some("hello".to_string())
        );
    }

    #[test]
    fn extract_string_from_enum() {
        assert_eq!(
            extract_string(&PropertyExpr::Enum(Name::new("Periodic"))),
            Some("Periodic".to_string())
        );
    }

    #[test]
    fn a_size_without_a_unit_is_in_bits() {
        let size = |value| extract_size_bits(&PropertyExpr::Integer(value, None));
        assert_eq!([42, 0, -1].map(size), [Some(42), Some(0), None]);
    }

    #[test]
    fn only_a_period_cannot_be_zero() {
        for (name, value, expected) in [
            ("Period", "0 ms", None),
            ("period", "0 ms", None),
            ("Period", "1 ps", Some(1)),
            ("Deadline", "0 ms", Some(0)),
            ("Deadline", "1 ps", Some(1)),
        ] {
            let props = make_props(&[("Timing_Properties", name, value)]);
            assert_eq!(get_timing_property(&props, name), expected, "{name}");
        }
    }

    // ── Typed-first accessor tests ─────────────────────────────

    #[test]
    fn timing_property_prefers_typed_expr() {
        let props = make_typed_props(
            "Timing_Properties",
            "Period",
            "10 ms",
            PropertyExpr::Integer(20, Some(Name::new("ms"))),
        );
        // Typed value is 20 ms, raw string says 10 ms -- typed wins
        assert_eq!(get_timing_property(&props, "Period"), Some(20_000_000_000));
    }

    #[test]
    fn execution_time_typed_range() {
        let expr = PropertyExpr::Range {
            min: Box::new(PropertyExpr::Integer(1, Some(Name::new("ms")))),
            max: Box::new(PropertyExpr::Integer(5, Some(Name::new("ms")))),
            delta: None,
        };
        let props = make_typed_props(
            "Timing_Properties",
            "Compute_Execution_Time",
            "1 ms .. 5 ms",
            expr,
        );
        assert_eq!(get_execution_time(&props), Some(5_000_000_000));
    }

    #[test]
    fn execution_time_range_typed() {
        let expr = PropertyExpr::Range {
            min: Box::new(PropertyExpr::Integer(2, Some(Name::new("ms")))),
            max: Box::new(PropertyExpr::Integer(8, Some(Name::new("ms")))),
            delta: None,
        };
        let props = make_typed_props(
            "Timing_Properties",
            "Compute_Execution_Time",
            "2 ms .. 8 ms",
            expr,
        );
        assert_eq!(
            get_execution_time_range(&props),
            Some((2_000_000_000, 8_000_000_000))
        );
    }

    #[test]
    fn processor_binding_typed_reference() {
        let props = make_typed_props(
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
            PropertyExpr::ReferenceValue("cpu1".to_string()),
        );
        assert_eq!(get_processor_binding(&props), Some("cpu1".to_string()));
    }

    #[test]
    fn size_property_typed_integer_with_unit() {
        let props = make_typed_props(
            "Memory_Properties",
            "Memory_Size",
            "256 KByte",
            PropertyExpr::Integer(256, Some(Name::new("KByte"))),
        );
        assert_eq!(
            get_size_property(&props, "Memory_Size"),
            Some(256 * 8 * 1024)
        );
    }

    #[test]
    fn memory_binding_typed_reference() {
        let props = make_typed_props(
            "Deployment_Properties",
            "Actual_Memory_Binding",
            "reference (ram)",
            PropertyExpr::ReferenceValue("ram".to_string()),
        );
        assert_eq!(get_memory_binding(&props), Some("ram".to_string()));
    }

    #[test]
    fn ai_ml_bool_typed() {
        let props = make_typed_props(
            "AI_ML",
            "OOD_Detection_Enabled",
            "true",
            PropertyExpr::Boolean(true),
        );
        assert_eq!(get_ai_ml_bool(&props, "OOD_Detection_Enabled"), Some(true));
    }

    #[test]
    fn ai_ml_integer_typed() {
        let props = make_typed_props(
            "AI_ML",
            "Max_Batch_Size",
            "16",
            PropertyExpr::Integer(16, None),
        );
        assert_eq!(get_ai_ml_integer(&props, "Max_Batch_Size"), Some(16));
    }

    #[test]
    fn confidence_threshold_typed_real() {
        let props = make_typed_props(
            "AI_ML",
            "Confidence_Threshold",
            "0.85",
            PropertyExpr::Real("0.85".to_string(), None),
        );
        assert_eq!(get_confidence_threshold(&props), Some(0.85));
    }

    #[test]
    fn ai_ml_string_typed_enum() {
        let props = make_typed_props(
            "AI_ML",
            "Inference_Mode",
            "Batch",
            PropertyExpr::Enum(Name::new("Batch")),
        );
        assert_eq!(
            get_ai_ml_string(&props, "Inference_Mode"),
            Some("Batch".to_string())
        );
    }

    #[test]
    fn fallback_latency_typed() {
        let props = make_typed_props(
            "AI_ML",
            "Fallback_Latency",
            "50 ms",
            PropertyExpr::Integer(50, Some(Name::new("ms"))),
        );
        assert_eq!(get_fallback_latency(&props), Some(50_000_000_000));
    }

    #[test]
    fn drift_detection_window_typed() {
        let props = make_typed_props(
            "AI_ML",
            "Drift_Detection_Window",
            "100 ms",
            PropertyExpr::Integer(100, Some(Name::new("ms"))),
        );
        assert_eq!(get_drift_detection_window(&props), Some(100_000_000_000));
    }

    #[test]
    fn inference_latency_range_typed() {
        let expr = PropertyExpr::Range {
            min: Box::new(PropertyExpr::Integer(20, Some(Name::new("ms")))),
            max: Box::new(PropertyExpr::Integer(60, Some(Name::new("ms")))),
            delta: None,
        };
        let props = make_typed_props("AI_ML", "Inference_Latency", "20 ms .. 60 ms", expr);
        assert_eq!(
            get_inference_latency_range(&props),
            Some((20_000_000_000, 60_000_000_000))
        );
    }

    // ── Typed with bad typed expr falls back to string ──────────

    #[test]
    fn typed_expr_bad_unit_falls_back_to_string() {
        let props = make_typed_props(
            "Timing_Properties",
            "Period",
            "10 ms",
            PropertyExpr::Integer(10, Some(Name::new("furlongs"))),
        );
        assert_eq!(get_timing_property(&props, "Period"), Some(10_000_000_000));
    }

    #[test]
    fn extract_time_ps_unit_value_with_real() {
        let inner = PropertyExpr::Real("2.5".to_string(), None);
        let expr = PropertyExpr::UnitValue(Box::new(inner), Name::new("ms"));
        assert_eq!(extract_time_ps(&expr), Some(2_500_000_000));
    }

    // ── Locking_Protocol / Critical_Section_Blocking (v0.7.1) ───

    #[test]
    fn locking_protocol_pip_string() {
        let props = make_props(&[(
            "Thread_Properties",
            "Locking_Protocol",
            "Priority_Inheritance_Protocol",
        )]);
        assert_eq!(get_locking_protocol(&props), Some(LockingProtocol::Pip));
    }

    #[test]
    fn locking_protocol_pcp_string() {
        let props = make_props(&[(
            "Thread_Properties",
            "Locking_Protocol",
            "Priority_Ceiling_Protocol",
        )]);
        assert_eq!(get_locking_protocol(&props), Some(LockingProtocol::Pcp));
    }

    #[test]
    fn locking_protocol_stop_for_lock() {
        let props = make_props(&[("Thread_Properties", "Locking_Protocol", "Stop_For_Lock")]);
        assert_eq!(
            get_locking_protocol(&props),
            Some(LockingProtocol::StopForLock)
        );
    }

    #[test]
    fn locking_protocol_none_string() {
        let props = make_props(&[("Thread_Properties", "Locking_Protocol", "None")]);
        assert_eq!(get_locking_protocol(&props), Some(LockingProtocol::None));
    }

    #[test]
    fn locking_protocol_case_insensitive() {
        let props = make_props(&[(
            "Thread_Properties",
            "Locking_Protocol",
            "priority_ceiling_protocol",
        )]);
        assert_eq!(get_locking_protocol(&props), Some(LockingProtocol::Pcp));
    }

    #[test]
    fn locking_protocol_typed_enum() {
        let props = make_typed_props(
            "Thread_Properties",
            "Locking_Protocol",
            "Priority_Inheritance_Protocol",
            PropertyExpr::Enum(Name::new("Priority_Inheritance_Protocol")),
        );
        assert_eq!(get_locking_protocol(&props), Some(LockingProtocol::Pip));
    }

    #[test]
    fn locking_protocol_unrecognised_returns_none() {
        let props = make_props(&[("Thread_Properties", "Locking_Protocol", "Spinlock")]);
        assert_eq!(get_locking_protocol(&props), None);
    }

    #[test]
    fn locking_protocol_missing_returns_none() {
        let props = PropertyMap::new();
        assert_eq!(get_locking_protocol(&props), None);
    }

    #[test]
    fn critical_section_blocking_parses_us() {
        let props = make_props(&[("Spar_Timing", "Critical_Section_Blocking", "100 us")]);
        assert_eq!(get_critical_section_blocking(&props), Some(100_000_000));
    }

    #[test]
    fn critical_section_blocking_typed() {
        let props = make_typed_props(
            "Spar_Timing",
            "Critical_Section_Blocking",
            "100 us",
            PropertyExpr::Integer(100, Some(Name::new("us"))),
        );
        assert_eq!(get_critical_section_blocking(&props), Some(100_000_000));
    }

    #[test]
    fn critical_section_blocking_missing_returns_none() {
        let props = PropertyMap::new();
        assert_eq!(get_critical_section_blocking(&props), None);
    }

    // ── Interrupt_Overhead (v0.9.3 Tier A #5 cont.) ──────────────────
    #[test]
    fn interrupt_overhead_parses_us_spar_timing() {
        let props = make_props(&[("Spar_Timing", "Interrupt_Overhead", "50 us")]);
        assert_eq!(get_interrupt_overhead(&props), Some(50_000_000));
    }

    #[test]
    fn interrupt_overhead_parses_us_legacy_spar_properties() {
        let props = make_props(&[("SPAR_Properties", "Interrupt_Overhead", "10 us")]);
        assert_eq!(get_interrupt_overhead(&props), Some(10_000_000));
    }

    #[test]
    fn interrupt_overhead_parses_bare() {
        let props = make_props(&[("", "Interrupt_Overhead", "25 us")]);
        assert_eq!(get_interrupt_overhead(&props), Some(25_000_000));
    }

    #[test]
    fn interrupt_overhead_typed() {
        let props = make_typed_props(
            "Spar_Timing",
            "Interrupt_Overhead",
            "50 us",
            PropertyExpr::Integer(50, Some(Name::new("us"))),
        );
        assert_eq!(get_interrupt_overhead(&props), Some(50_000_000));
    }

    #[test]
    fn interrupt_overhead_missing_returns_none() {
        let props = PropertyMap::new();
        assert_eq!(get_interrupt_overhead(&props), None);
    }
}

// ── Processor grouping by resolved binding (#498) ─────────────────────

/// Group key for threads with no processor binding.
pub(crate) const UNBOUND: &str = "__unbound__";

/// Groups threads (and ISRs) by the processor their binding RESOLVES to
/// (REQ-AADL-BINDING-CONSUMERS-001).
///
/// The binding is resolved from the component that declared it, as
/// binding_rules resolves it (REQ-AADL-REF-CONTEXT-001), so analyses agree
/// with the validator about where a thread runs: `cpu` and `hw.cpu` naming
/// one processor share a group, and two different processors named `cpu` do
/// not. A binding that does not resolve keeps its string key, as before.
/// Each group remembers the first binding text seen for it, which is what
/// diagnostics print, so messages read as they did.
#[derive(Default)]
pub(crate) struct ProcessorGroups {
    display: rustc_hash::FxHashMap<String, String>,
    resolved: rustc_hash::FxHashMap<String, spar_hir_def::instance::ComponentInstanceIdx>,
}

impl ProcessorGroups {
    /// The canonical key of a PROCESSOR instance: the key a binding that
    /// resolves to it gets. A NUL cannot occur in an AADL name, so this never
    /// collides with an unresolved binding string.
    pub(crate) fn processor_key(
        instance: &spar_hir_def::instance::SystemInstance,
        idx: spar_hir_def::instance::ComponentInstanceIdx,
    ) -> String {
        format!("\0{}", instance.component_instance_path(idx))
    }

    /// The group key for `comp`'s processor binding, whose text is
    /// `binding` (from [`get_processor_binding`]); [`UNBOUND`] when absent.
    pub(crate) fn key(
        &mut self,
        instance: &spar_hir_def::instance::SystemInstance,
        comp: spar_hir_def::instance::ComponentInstanceIdx,
        binding: Option<&str>,
    ) -> String {
        let Some(binding) = binding else {
            self.display
                .entry(UNBOUND.to_string())
                .or_insert_with(|| UNBOUND.to_string());
            return UNBOUND.to_string();
        };
        let resolved =
            spar_hir_def::overlay::actual_processor_binding_with_overlay(instance, comp, None);
        let key = match resolved {
            Some(idx) => {
                let key = Self::processor_key(instance, idx);
                self.resolved.insert(key.clone(), idx);
                key
            }
            None => binding.to_string(),
        };
        self.display
            .entry(key.clone())
            .or_insert_with(|| binding.to_string());
        key
    }

    /// The name diagnostics print for the group `key`.
    pub(crate) fn display<'a>(&'a self, key: &'a str) -> &'a str {
        self.display.get(key).map(String::as_str).unwrap_or(key)
    }

    /// The processor the group `key` resolved to, if it did.
    pub(crate) fn resolved(
        &self,
        key: &str,
    ) -> Option<spar_hir_def::instance::ComponentInstanceIdx> {
        self.resolved.get(key).copied()
    }
}

/// Whether `comp`'s binding property `prop` — whose reference target is
/// `reference_name` (`hw.ram` in `reference (hw.ram)`) — names the component
/// `target` (#498, REQ-AADL-BINDING-CONSUMERS-001).
///
/// The reference resolves from the component that declared the association,
/// as binding_rules resolves it (REQ-AADL-REF-CONTEXT-001), and is compared by
/// IDENTITY: two buses both named `bus` are different buses, and `hw.ram`
/// names `ram`. A reference that does not resolve from its declarer falls back
/// to a case-insensitive comparison of the whole name with `target`'s name, as
/// before — never a substring.
pub(crate) fn binding_names(
    instance: &spar_hir_def::instance::SystemInstance,
    comp: spar_hir_def::instance::ComponentInstanceIdx,
    prop: &str,
    reference_name: &str,
    target: spar_hir_def::instance::ComponentInstanceIdx,
) -> bool {
    let ctx = instance.reference_context(comp, "Deployment_Properties", prop);
    match instance.resolve_reference(ctx, reference_name) {
        Some(idx) => idx == target,
        None => reference_name
            .trim()
            .eq_ignore_ascii_case(instance.component(target).name.as_str()),
    }
}

const ACB: &str = "Actual_Connection_Binding";

/// The name a binding value refers to: the target of `reference (...)`, or
/// the whole value as a plain name.
fn binding_target(val: &str) -> &str {
    extract_reference_target(val).unwrap_or_else(|| val.trim().trim_matches(['(', ')']).trim())
}

/// The connection's OWN `Actual_Connection_Binding` (inline `{ ... }` on the
/// connection, or `applies to <conn>`; both lower onto the per-connection
/// property map), compared with `bus` by identity from the component that
/// declared it. `None` when the connection has no binding of its own.
pub(crate) fn connection_own_binding_is(
    instance: &spar_hir_def::instance::SystemInstance,
    conn: spar_hir_def::instance::ConnectionInstanceIdx,
    bus: spar_hir_def::instance::ComponentInstanceIdx,
) -> Option<bool> {
    let props = instance.properties_for_connection(conn);
    let val = props
        .get("Deployment_Properties", ACB)
        .or_else(|| props.get("", ACB))?;
    let name = binding_target(val);
    let ctx = instance.connection_reference_context(conn, "Deployment_Properties", ACB);
    Some(match instance.resolve_reference(ctx, name) {
        Some(idx) => idx == bus,
        None => name.eq_ignore_ascii_case(instance.component(bus).name.as_str()),
    })
}

/// Whether connection `conn`, owned by `owner`, is bound to `bus`.
///
/// The connection's own binding governs when it has one; only a connection
/// with none inherits the owning component's, the legacy form, which applies
/// to all its connections. Same precedence as `wrpc_binding` and `wctt`.
pub(crate) fn connection_bound_to(
    instance: &spar_hir_def::instance::SystemInstance,
    owner: spar_hir_def::instance::ComponentInstanceIdx,
    conn: spar_hir_def::instance::ConnectionInstanceIdx,
    bus: spar_hir_def::instance::ComponentInstanceIdx,
) -> bool {
    if let Some(own) = connection_own_binding_is(instance, conn, bus) {
        return own;
    }
    let owner_props = instance.properties_for(owner);
    match owner_props
        .get("Deployment_Properties", ACB)
        .or_else(|| owner_props.get("", ACB))
    {
        // By identity, from the declaring component (#498). A value that is
        // not a `reference (...)` is compared as a whole name; it used to be a
        // SUBSTRING match, so `bus` matched `can_bus`.
        Some(val) => binding_names(instance, owner, ACB, binding_target(val), bus),
        None => false,
    }
}
