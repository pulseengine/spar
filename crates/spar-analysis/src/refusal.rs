//! Why a command must not give a result for a model
//! (REQ-CLI-NO-RESULT-FOR-INCOMPLETE-MODEL-001).
//!
//! Every command except `analyze` and `instance`, which show the same errors
//! themselves, asks here before it goes on.

use spar_hir_def::instance::{InstanceDiagnostic, SystemInstance};

use crate::property_values;

fn line(diagnostic: &InstanceDiagnostic) -> String {
    let path: Vec<_> = diagnostic.path.iter().map(|n| n.as_str()).collect();
    format!("{} (at {})\n", diagnostic.message, path.join("/"))
}

/// One line for each part of the model that is missing and for each value
/// spar cannot read. `None` if there is neither.
pub fn refusal(instance: &SystemInstance) -> Option<String> {
    let missing = instance.diagnostics.iter().filter(|d| !d.not_checked);
    let mut report: String = missing.map(|d| format!("error: {}", line(d))).collect();
    for value in property_values::check(instance) {
        let path = value.path.join("/");
        report.push_str(&format!("error: {} (at {path})\n", value.message));
    }
    (!report.is_empty()).then_some(report)
}

/// One line for each thing spar did not check while it built the model.
pub fn not_checked(instance: &SystemInstance) -> String {
    let open = instance.diagnostics.iter().filter(|d| d.not_checked);
    open.map(|d| format!("warning: {}", line(d))).collect()
}

#[cfg(test)]
mod tests;
