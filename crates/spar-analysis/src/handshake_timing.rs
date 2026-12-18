//! Per-obligation timing check (spar#749 b).
//!
//! After Safety Handshakes (arXiv 2612.27056, Eq. 3): a guardian may hold an
//! obligation only if
//!
//! ```text
//! Check_Period + Monitor_Latency + Decision_Time + Comms_Time
//!   + Actuation_Time + Recovery_Time + Margin <= Time_To_Irrecoverable
//! ```
//!
//! An obligation is any holder of `Spar_Handshake::Time_To_Irrecoverable`:
//!
//! - **On a component**, every one of the seven terms must be declared
//!   (`0 ms` is a declaration; an absent term is not zero) and their sum is
//!   compared with `Time_To_Irrecoverable`.
//! - **On an end-to-end flow**, the flow is the reaction chain: its computed
//!   worst-case latency (from the latency analysis) stands for the first five
//!   terms, and the flow's own property block declares `Recovery_Time`,
//!   `Margin` and `Time_To_Irrecoverable`. Declaring any of the five chain
//!   terms on the flow as well is an error, because it would count them twice.
//!
//! An obligation that cannot be checked is never reported as met: a missing
//! term or an uncomputed flow latency is an Error, and a flow whose latency
//! is incomplete (some element carries no timing) is a Warning unless even
//! its partial worst case already exceeds the bound, which is an Error.

use std::collections::HashMap;

use spar_hir_def::instance::SystemInstance;
use spar_hir_def::properties::PropertyMap;
use spar_hir_def::property_value::parse_time_value;

use crate::latency::LatencyAnalysis;
use crate::property_accessors::extract_time_ps;
use crate::{Analysis, AnalysisDiagnostic, DiagnosticData, Severity, component_path};

const SET: &str = "Spar_Handshake";
const IRR: &str = "Time_To_Irrecoverable";
/// The terms a flow's worst-case latency stands for, in Eq. 3 order.
const CHAIN_TERMS: [&str; 5] = [
    "Check_Period",
    "Monitor_Latency",
    "Decision_Time",
    "Comms_Time",
    "Actuation_Time",
];
/// The terms an obligation always declares itself.
const OWN_TERMS: [&str; 2] = ["Recovery_Time", "Margin"];

/// The per-obligation timing check.
pub struct HandshakeTimingAnalysis;

/// A `Spar_Handshake::<name>` time in picoseconds. Only the qualified name is
/// read: `Margin` alone is too common a name to claim.
fn term(props: &PropertyMap, name: &str) -> Option<u64> {
    if let Some(expr) = props.get_typed(SET, name)
        && let Some(ps) = extract_time_ps(expr)
    {
        return Some(ps);
    }
    parse_time_value(props.get(SET, name)?)
}

/// True when `props` sets any `Spar_Handshake` property.
fn declares_any(props: &PropertyMap) -> bool {
    CHAIN_TERMS
        .iter()
        .chain(OWN_TERMS.iter())
        .chain(std::iter::once(&IRR))
        .any(|n| props.get(SET, n).is_some())
}

/// The `Spar_Handshake` properties `props` sets to something that does not
/// read as a time, as `Name => 'raw'`. Such a term is neither present nor
/// absent: it must stop the check, not be treated as missing (which would turn
/// an unreadable `Time_To_Irrecoverable` into "holds no obligation").
fn unreadable(props: &PropertyMap) -> Vec<String> {
    CHAIN_TERMS
        .iter()
        .chain(OWN_TERMS.iter())
        .chain(std::iter::once(&IRR))
        .filter_map(|n| {
            let raw = props.get(SET, n)?;
            term(props, n).is_none().then(|| format!("{n} => '{raw}'"))
        })
        .collect()
}

fn ms(ps: u64) -> f64 {
    ps as f64 / 1_000_000_000.0
}

impl HandshakeTimingAnalysis {
    fn diag(&self, severity: Severity, message: String, path: Vec<String>) -> AnalysisDiagnostic {
        AnalysisDiagnostic {
            severity,
            message,
            path,
            analysis: self.name().to_string(),
            data: None,
        }
    }

    /// Compare a complete sum with the bound: Error over, Info within.
    fn verdict(
        &self,
        what: &str,
        terms: &[(&str, u64)],
        irr_ps: u64,
        path: Vec<String>,
    ) -> AnalysisDiagnostic {
        let sum = terms.iter().fold(0u64, |a, (_, v)| a.saturating_add(*v));
        let parts = terms
            .iter()
            .map(|(n, v)| format!("{n} {:.3}", ms(*v)))
            .collect::<Vec<_>>()
            .join(" + ");
        if sum > irr_ps {
            self.diag(
                Severity::Error,
                format!(
                    "obligation {what}: {parts} = {:.3} ms exceeds Time_To_Irrecoverable \
                     {:.3} ms by {:.3} ms",
                    ms(sum),
                    ms(irr_ps),
                    ms(sum - irr_ps),
                ),
                path,
            )
        } else {
            self.diag(
                Severity::Info,
                format!(
                    "obligation {what}: {parts} = {:.3} ms fits Time_To_Irrecoverable \
                     {:.3} ms with {:.3} ms to spare",
                    ms(sum),
                    ms(irr_ps),
                    ms(irr_ps - sum),
                ),
                path,
            )
        }
    }
}

impl Analysis for HandshakeTimingAnalysis {
    fn name(&self) -> &str {
        "handshake_timing"
    }

    fn analyze(&self, instance: &SystemInstance) -> Vec<AnalysisDiagnostic> {
        let mut diags = Vec::new();

        // Component obligations: all seven terms declared on the component.
        for (idx, _) in instance.all_components() {
            let props = instance.properties_for(idx);
            if !declares_any(props) {
                continue;
            }
            let path = component_path(instance, idx);
            let what = format!("'{}'", path.join("."));
            let bad = unreadable(props);
            if !bad.is_empty() {
                diags.push(self.diag(
                    Severity::Error,
                    format!(
                        "{what}: not checked, Spar_Handshake::{} is not a time",
                        bad.join(", Spar_Handshake::"),
                    ),
                    path,
                ));
                continue;
            }
            let Some(irr) = term(props, IRR) else {
                diags.push(self.diag(
                    Severity::Warning,
                    format!(
                        "{what} declares Spar_Handshake terms but no Time_To_Irrecoverable, \
                         so it holds no obligation and nothing is checked"
                    ),
                    path,
                ));
                continue;
            };
            let names: Vec<&str> = CHAIN_TERMS
                .iter()
                .chain(OWN_TERMS.iter())
                .copied()
                .collect();
            let missing: Vec<&str> = names
                .iter()
                .copied()
                .filter(|n| term(props, n).is_none())
                .collect();
            if !missing.is_empty() {
                diags.push(self.diag(
                    Severity::Error,
                    format!(
                        "obligation {what}: not checked, Spar_Handshake::{} not declared \
                         (an absent term is not zero; declare 0 ms if it is)",
                        missing.join(", Spar_Handshake::"),
                    ),
                    path,
                ));
                continue;
            }
            let terms: Vec<(&str, u64)> = names
                .iter()
                .map(|n| (*n, term(props, n).unwrap_or(0)))
                .collect();
            diags.push(self.verdict(&what, &terms, irr, path));
        }

        // Flow obligations: the flow's worst case stands for the chain terms.
        let flows: Vec<_> = instance
            .end_to_end_flows
            .iter()
            .filter(|(_, f)| declares_any(&f.properties))
            .collect();
        if flows.is_empty() {
            return diags;
        }
        let mut latency: HashMap<(String, String), (u64, bool)> = HashMap::new();
        for d in LatencyAnalysis.analyze(instance) {
            if let Some(DiagnosticData::FlowLatency {
                flow,
                owner,
                worst_ps,
                incomplete,
                ..
            }) = d.data
            {
                latency.insert((owner, flow), (worst_ps, incomplete));
            }
        }
        for (_, flow) in flows {
            let props = &flow.properties;
            let path = component_path(instance, flow.owner);
            let owner = path.join(".");
            let what = format!("on end-to-end flow '{}' of '{owner}'", flow.name);
            let bad = unreadable(props);
            if !bad.is_empty() {
                diags.push(self.diag(
                    Severity::Error,
                    format!(
                        "end-to-end flow '{}' of '{owner}': not checked, Spar_Handshake::{} is \
                         not a time",
                        flow.name,
                        bad.join(", Spar_Handshake::"),
                    ),
                    path,
                ));
                continue;
            }
            let Some(irr) = term(props, IRR) else {
                diags.push(self.diag(
                    Severity::Warning,
                    format!(
                        "end-to-end flow '{}' of '{owner}' declares Spar_Handshake terms but \
                         no Time_To_Irrecoverable, so it holds no obligation and nothing is \
                         checked",
                        flow.name
                    ),
                    path,
                ));
                continue;
            };
            let doubled: Vec<&str> = CHAIN_TERMS
                .iter()
                .copied()
                .filter(|n| props.get(SET, n).is_some())
                .collect();
            if !doubled.is_empty() {
                diags.push(self.diag(
                    Severity::Error,
                    format!(
                        "obligation {what}: Spar_Handshake::{} declared on the flow, but the \
                         flow's computed latency already covers the check, monitor, decision, \
                         comms and actuation terms; declare the chain either as terms on a \
                         component or as a flow, not both",
                        doubled.join(", Spar_Handshake::"),
                    ),
                    path,
                ));
                continue;
            }
            let missing: Vec<&str> = OWN_TERMS
                .iter()
                .copied()
                .filter(|n| term(props, n).is_none())
                .collect();
            if !missing.is_empty() {
                diags.push(self.diag(
                    Severity::Error,
                    format!(
                        "obligation {what}: not checked, Spar_Handshake::{} not declared \
                         (an absent term is not zero; declare 0 ms if it is)",
                        missing.join(", Spar_Handshake::"),
                    ),
                    path,
                ));
                continue;
            }
            let rec = term(props, "Recovery_Time").unwrap_or(0);
            let margin = term(props, "Margin").unwrap_or(0);
            let Some(&(worst, incomplete)) =
                latency.get(&(owner.clone(), flow.name.as_str().to_string()))
            else {
                diags.push(self.diag(
                    Severity::Error,
                    format!(
                        "obligation {what}: not checked, the flow's latency was not computed \
                         (see the latency analysis for why)"
                    ),
                    path,
                ));
                continue;
            };
            let terms = [
                ("flow worst case", worst),
                ("Recovery_Time", rec),
                ("Margin", margin),
            ];
            let sum = worst.saturating_add(rec).saturating_add(margin);
            if incomplete && sum <= irr {
                diags.push(self.diag(
                    Severity::Warning,
                    format!(
                        "obligation {what}: not checked, some elements on the flow carry no \
                         timing, so its worst case {:.3} ms is only a lower bound",
                        ms(worst)
                    ),
                    path,
                ));
                continue;
            }
            diags.push(self.verdict(&what, &terms, irr, path));
        }
        diags
    }
}
