//! Rate Monotonic Scheduling analysis (AS5506 timing properties).
//!
//! Performs Rate Monotonic Analysis (RMA) on threads grouped by processor
//! binding. Checks utilization bounds to determine schedulability.
//!
//! # Algorithm
//!
//! For each processor with bound threads:
//! 1. Compute utilization U = Σ(Ci/Ti) where Ci is worst-case execution time
//!    and Ti is the period.
//! 2. If U > 1.0, the processor is overloaded (error).
//! 3. If U ≤ RMA bound n(2^(1/n) - 1), guaranteed schedulable.
//! 4. If RMA bound < U ≤ 1.0, schedulability is uncertain (warning).

use rustc_hash::FxHashMap;

use spar_hir_def::instance::{ComponentInstanceIdx, SystemInstance};
use spar_hir_def::item_tree::ComponentCategory;

use spar_hir_def::instance::SystemOperationMode;

use crate::modal::is_component_active_in_som;
use crate::property_accessors::{
    ProcessorGroups, UNBOUND, get_execution_time, get_execution_time_range, get_processor_binding,
    get_timing_property,
};
use crate::{Analysis, AnalysisDiagnostic, ModalAnalysis, Severity, component_path};

/// Rate Monotonic scheduling analysis.
pub struct SchedulingAnalysis;

impl Analysis for SchedulingAnalysis {
    fn name(&self) -> &str {
        "scheduling"
    }

    fn as_modal(&self) -> Option<&dyn ModalAnalysis> {
        Some(self)
    }

    fn analyze(&self, instance: &SystemInstance) -> Vec<AnalysisDiagnostic> {
        // Severity rationale (STPA-REQ-016):
        //   Error   — processor utilization exceeds 100%
        //   Warning — missing Period/Execution_Time/binding, utilization exceeds RMA bound
        //   Info    — processor utilization summary, modal awareness note
        let mut diags = Vec::new();

        // Collect thread timing info and group by processor binding.
        // Key: processor name (or "__unbound__" for threads without binding).
        let mut processor_threads: FxHashMap<String, Vec<ThreadInfo>> = FxHashMap::default();
        let mut groups = ProcessorGroups::default();

        for (comp_idx, comp) in instance.all_components() {
            if comp.category != ComponentCategory::Thread {
                continue;
            }

            // Skip threads with non-empty in_modes during default (non-modal)
            // scheduling so we don't over-estimate utilisation.
            if !comp.in_modes.is_empty() {
                continue;
            }

            let path = component_path(instance, comp_idx);
            let props = instance.properties_for(comp_idx);

            // Extract Period
            let period_ps = get_timing_property(props, "Period");
            // Extract Compute_Execution_Time (worst case from range, or single value)
            let exec_ps = get_execution_time(props);

            if period_ps.is_none() {
                diags.push(AnalysisDiagnostic {
                    severity: Severity::Warning,
                    message: format!(
                        "thread '{}' has no Period property (required for scheduling analysis)",
                        comp.name
                    ),
                    path: path.clone(),
                    analysis: self.name().to_string(),
                    data: None,
                });
            }

            if exec_ps.is_none() {
                diags.push(AnalysisDiagnostic {
                    severity: Severity::Warning,
                    message: format!(
                        "thread '{}' has no Compute_Execution_Time property (required for scheduling analysis)",
                        comp.name
                    ),
                    path: path.clone(),
                    analysis: self.name().to_string(),
                    data: None,
                });
            }

            // STPA-REQ-013: Execution time range validation (min <= max, max <= period)
            if let Some((min_ps, max_ps)) = get_execution_time_range(props) {
                if min_ps > max_ps {
                    diags.push(AnalysisDiagnostic {
                        severity: Severity::Error,
                        message: format!(
                            "thread '{}' Compute_Execution_Time range has min ({:.3} ms) > max ({:.3} ms)",
                            comp.name,
                            min_ps as f64 / 1_000_000_000.0,
                            max_ps as f64 / 1_000_000_000.0,
                        ),
                        path: path.clone(),
                        analysis: self.name().to_string(),
                        data: None,
                    });
                }
                if let Some(period) = period_ps
                    && max_ps > period
                {
                    diags.push(AnalysisDiagnostic {
                        severity: Severity::Error,
                        message: format!(
                            "thread '{}' worst-case execution time ({:.3} ms) exceeds period ({:.3} ms)",
                            comp.name,
                            max_ps as f64 / 1_000_000_000.0,
                            period as f64 / 1_000_000_000.0,
                        ),
                        path: path.clone(),
                        analysis: self.name().to_string(),
                        data: None,
                    });
                }
            }

            // STPA-REQ-008: Validate that explicit Deadline property is set
            let deadline_ps = get_timing_property(props, "Deadline");
            if period_ps.is_some() && deadline_ps.is_none() {
                diags.push(AnalysisDiagnostic {
                    severity: Severity::Info,
                    message: format!(
                        "thread '{}' has Period but no explicit Deadline property \
                         (implicit deadline equals period; set Deadline for constrained-deadline tasks)",
                        comp.name
                    ),
                    path: path.clone(),
                    analysis: self.name().to_string(),
                    data: None,
                });
            }

            // Get processor binding
            let binding = get_processor_binding(props);
            if binding.is_none() {
                diags.push(AnalysisDiagnostic {
                    severity: Severity::Warning,
                    message: format!(
                        "thread '{}' has no Actual_Processor_Binding (cannot determine target processor)",
                        comp.name
                    ),
                    path: path.clone(),
                    analysis: self.name().to_string(),
                    data: None,
                });
            }

            let proc_key = groups.key(instance, comp_idx, binding.as_deref());

            if let (Some(period), Some(exec)) = (period_ps, exec_ps) {
                processor_threads
                    .entry(proc_key)
                    .or_default()
                    .push(ThreadInfo {
                        name: comp.name.as_str().to_string(),
                        period_ps: period,
                        exec_ps: exec,
                        comp_idx,
                    });
            }
        }

        check_partitions_together(instance, &processor_threads, &groups, &mut diags);

        // For each processor, compute utilization and check RMA bound
        for (proc_key, threads) in &processor_threads {
            if proc_key == UNBOUND {
                // Skip unbound threads for RMA check (already warned above)
                continue;
            }

            let n = threads.len();
            if n == 0 {
                continue;
            }

            let utilization: f64 = threads
                .iter()
                .map(|t| t.exec_ps as f64 / t.period_ps as f64)
                .sum();

            let rma_bound = rma_utilization_bound(n);

            // Find processor component for the path
            let proc_name = groups.display(proc_key);
            let proc_path = groups
                .resolved(proc_key)
                .map(|idx| component_path(instance, idx))
                .unwrap_or_else(|| find_processor_path(instance, proc_name));

            if utilization > 1.0 {
                diags.push(AnalysisDiagnostic {
                    severity: Severity::Error,
                    message: format!(
                        "processor '{}' is overloaded: utilization {:.1}% ({} threads, bound is 100%)",
                        proc_name,
                        utilization * 100.0,
                        n
                    ),
                    path: proc_path.clone(),
                    analysis: self.name().to_string(),
                    data: None,
                });
            } else if utilization > rma_bound {
                diags.push(AnalysisDiagnostic {
                    severity: Severity::Warning,
                    message: format!(
                        "processor '{}' utilization {:.1}% exceeds RMA bound {:.1}% for {} tasks \
                         (may miss deadlines under rate monotonic scheduling)",
                        proc_name,
                        utilization * 100.0,
                        rma_bound * 100.0,
                        n
                    ),
                    path: proc_path.clone(),
                    analysis: self.name().to_string(),
                    data: None,
                });
            }

            // STPA-REQ-001: Cross-check between RMA and EDF schedulability.
            // EDF can schedule any task set with U <= 1.0 (necessary and sufficient
            // for independent, preemptive tasks on a uniprocessor). If RMA says
            // "not schedulable" but EDF says "schedulable", report the discrepancy
            // so the engineer knows switching to EDF would help.
            let edf_schedulable = utilization <= 1.0;
            let rma_schedulable = utilization <= rma_bound;

            if edf_schedulable && !rma_schedulable {
                diags.push(AnalysisDiagnostic {
                    severity: Severity::Info,
                    message: format!(
                        "processor '{}' cross-check: not guaranteed schedulable under RMA \
                         (U={:.1}% > RMA bound {:.1}%) but schedulable under EDF (U <= 100%); \
                         consider EDF scheduling or response-time analysis",
                        proc_name,
                        utilization * 100.0,
                        rma_bound * 100.0,
                    ),
                    path: proc_path.clone(),
                    analysis: self.name().to_string(),
                    data: None,
                });
            }

            // Always emit info with utilization
            diags.push(AnalysisDiagnostic {
                severity: Severity::Info,
                message: format!(
                    "processor '{}' utilization: {:.1}% ({} threads, RMA bound: {:.1}%)",
                    proc_name,
                    utilization * 100.0,
                    n,
                    rma_bound * 100.0
                ),
                path: proc_path,
                analysis: self.name().to_string(),
                data: None,
            });
        }

        // STPA-REQ-003: Sensitivity analysis — perturb execution times by +10% and
        // check if schedulability conclusion changes. This reveals fragile task sets
        // with thin margins.
        for (proc_key, threads) in &processor_threads {
            if proc_key == UNBOUND || threads.is_empty() {
                continue;
            }

            let n = threads.len();
            let rma_bound = rma_utilization_bound(n);
            let nominal_util: f64 = threads
                .iter()
                .map(|t| t.exec_ps as f64 / t.period_ps as f64)
                .sum();
            let perturbed_util = nominal_util * 1.1; // +10% perturbation

            let proc_name = groups.display(proc_key);
            let proc_path = groups
                .resolved(proc_key)
                .map(|idx| component_path(instance, idx))
                .unwrap_or_else(|| find_processor_path(instance, proc_name));

            // If nominal passes RMA but +10% fails, the margin is thin
            if nominal_util <= rma_bound && perturbed_util > rma_bound {
                diags.push(AnalysisDiagnostic {
                    severity: Severity::Warning,
                    message: format!(
                        "processor '{}' sensitivity: a 10% increase in execution times \
                         would exceed the RMA bound ({:.1}% -> {:.1}%, bound {:.1}%); \
                         consider increasing timing margins",
                        proc_name,
                        nominal_util * 100.0,
                        perturbed_util * 100.0,
                        rma_bound * 100.0,
                    ),
                    path: proc_path.clone(),
                    analysis: self.name().to_string(),
                    data: None,
                });
            }

            // If nominal passes EDF (U<=1.0) but +10% fails, the margin is very thin
            if nominal_util <= 1.0 && perturbed_util > 1.0 {
                diags.push(AnalysisDiagnostic {
                    severity: Severity::Warning,
                    message: format!(
                        "processor '{}' sensitivity: a 10% increase in execution times \
                         would exceed 100% utilization ({:.1}% -> {:.1}%); \
                         the system has critically thin timing margins",
                        proc_name,
                        nominal_util * 100.0,
                        perturbed_util * 100.0,
                    ),
                    path: proc_path.clone(),
                    analysis: self.name().to_string(),
                    data: None,
                });
            }

            // STPA-REQ-021: Clock drift margin advisory.
            // In multi-rate systems, clock drift can cause period jitter. Warn
            // if utilization is above 80% since drift makes tight systems fragile.
            if nominal_util > 0.8 && nominal_util <= 1.0 {
                diags.push(AnalysisDiagnostic {
                    severity: Severity::Info,
                    message: format!(
                        "processor '{}' clock drift advisory: utilization {:.1}% is above 80%; \
                         clock drift between processors may cause period jitter that \
                         increases effective utilization — consider a timing margin \
                         (SPAR_Properties::Clock_Drift_Margin)",
                        proc_name,
                        nominal_util * 100.0,
                    ),
                    path: proc_path.clone(),
                    analysis: self.name().to_string(),
                    data: None,
                });
            }

            // STPA-REQ-022: Interrupt and context-switch overhead advisory.
            // Warn when overhead is not accounted for in WCET.
            let has_any_overhead_prop = threads.iter().any(|t| {
                let props = instance.properties_for(t.comp_idx);
                // Check for standard or custom overhead properties
                props
                    .get("Timing_Properties", "Context_Switch_Time")
                    .is_some()
                    || props.get("", "Context_Switch_Time").is_some()
                    || props.get("SPAR_Properties", "Interrupt_Overhead").is_some()
                    || props.get("", "Interrupt_Overhead").is_some()
            });

            if !has_any_overhead_prop {
                diags.push(AnalysisDiagnostic {
                    severity: Severity::Info,
                    message: format!(
                        "processor '{}' has {} threads but no Context_Switch_Time or \
                         Interrupt_Overhead properties set; WCET values may underestimate \
                         actual execution time if overhead is not included in \
                         Compute_Execution_Time",
                        proc_name, n,
                    ),
                    path: proc_path.clone(),
                    analysis: self.name().to_string(),
                    data: None,
                });
            }

            // STPA-REQ-023: Shared resource blocking time (priority inversion).
            // Check if any threads have priority inversion protocol properties.
            // If threads share a processor but no concurrency protocol is specified,
            // warn about potential priority inversion.
            if n >= 2 {
                let has_any_protocol = threads.iter().any(|t| {
                    let props = instance.properties_for(t.comp_idx);
                    // Priority's own name is `Thread_Properties::Priority`
                    // (#529); `Deployment_Properties::Priority` is a
                    // non-standard legacy spelling still accepted.
                    props.get("Thread_Properties", "Priority").is_some()
                        || props.get("Deployment_Properties", "Priority").is_some()
                        || props.get("", "Priority").is_some()
                        || props
                            .get("Deployment_Properties", "Concurrency_Control_Protocol")
                            .is_some()
                        || props.get("", "Concurrency_Control_Protocol").is_some()
                });

                if !has_any_protocol {
                    diags.push(AnalysisDiagnostic {
                        severity: Severity::Info,
                        message: format!(
                            "processor '{}' has {} threads but no Priority or \
                             Concurrency_Control_Protocol properties set; if threads \
                             share resources, priority inversion blocking time should \
                             be accounted for in Compute_Execution_Time",
                            proc_name, n,
                        ),
                        path: proc_path,
                        analysis: self.name().to_string(),
                        data: None,
                    });
                }
            }
        }

        // STPA-REQ-017: Note modal awareness
        if !instance.system_operation_modes.is_empty() {
            diags.push(AnalysisDiagnostic {
                severity: Severity::Info,
                message: format!(
                    "{} analysis used default property values; {} system operation mode(s) exist but modal property evaluation is not yet fully supported",
                    self.name(),
                    instance.system_operation_modes.len()
                ),
                path: vec!["root".to_string()],
                analysis: self.name().to_string(),
                data: None,
            });
        }

        diags
    }
}

impl ModalAnalysis for SchedulingAnalysis {
    fn analyze_in_mode(
        &self,
        instance: &SystemInstance,
        som: &SystemOperationMode,
    ) -> Vec<AnalysisDiagnostic> {
        let mut diags = Vec::new();

        // Collect threads active in this SOM, grouped by processor binding.
        let mut processor_threads: FxHashMap<String, Vec<ThreadInfo>> = FxHashMap::default();
        let mut groups = ProcessorGroups::default();

        for (comp_idx, comp) in instance.all_components() {
            if comp.category != ComponentCategory::Thread {
                continue;
            }

            // Only include threads that are active in this SOM.
            if !is_component_active_in_som(instance, comp_idx, som) {
                continue;
            }

            // The thread's values in THIS SOM: a modal association gives the
            // value of the mode the SOM selects for its declarer
            // (REQ-AADL-MODAL-PROPERTY-VALUES-001).
            let props = &*instance.properties_in_som(comp_idx, som);
            let period_ps = get_timing_property(props, "Period");
            let exec_ps = get_execution_time(props);
            let binding = get_processor_binding(props);
            let proc_key = groups.key(instance, comp_idx, binding.as_deref());

            if let (Some(period), Some(exec)) = (period_ps, exec_ps) {
                processor_threads
                    .entry(proc_key)
                    .or_default()
                    .push(ThreadInfo {
                        name: comp.name.as_str().to_string(),
                        period_ps: period,
                        exec_ps: exec,
                        comp_idx,
                    });
            }
        }

        check_partitions_together(instance, &processor_threads, &groups, &mut diags);

        // Run RMA per processor for the threads active in this SOM.
        for (proc_key, threads) in &processor_threads {
            if proc_key == UNBOUND || threads.is_empty() {
                continue;
            }

            let n = threads.len();
            let utilization: f64 = threads
                .iter()
                .map(|t| t.exec_ps as f64 / t.period_ps as f64)
                .sum();
            let rma_bound = rma_utilization_bound(n);
            let proc_name = groups.display(proc_key);
            let proc_path = groups
                .resolved(proc_key)
                .map(|idx| component_path(instance, idx))
                .unwrap_or_else(|| find_processor_path(instance, proc_name));

            if utilization > 1.0 {
                diags.push(AnalysisDiagnostic {
                    severity: Severity::Error,
                    message: format!(
                        "processor '{}' is overloaded: utilization {:.1}% ({} threads, bound is 100%)",
                        proc_name,
                        utilization * 100.0,
                        n
                    ),
                    path: proc_path.clone(),
                    analysis: self.name().to_string(),
                    data: None,
                });
            } else if utilization > rma_bound {
                diags.push(AnalysisDiagnostic {
                    severity: Severity::Warning,
                    message: format!(
                        "processor '{}' utilization {:.1}% exceeds RMA bound {:.1}% for {} tasks \
                         (may miss deadlines under rate monotonic scheduling)",
                        proc_name,
                        utilization * 100.0,
                        rma_bound * 100.0,
                        n
                    ),
                    path: proc_path.clone(),
                    analysis: self.name().to_string(),
                    data: None,
                });
            }

            diags.push(AnalysisDiagnostic {
                severity: Severity::Info,
                message: format!(
                    "processor '{}' utilization: {:.1}% ({} threads, RMA bound: {:.1}%)",
                    proc_name,
                    utilization * 100.0,
                    n,
                    rma_bound * 100.0
                ),
                path: proc_path,
                analysis: self.name().to_string(),
                data: None,
            });
        }

        diags
    }
}

/// The threads of all partitions of one processor share that processor
/// (REQ-RTA-PARTITION-NOT-CHECKED-001).
fn check_partitions_together(
    instance: &SystemInstance,
    threads: &FxHashMap<String, Vec<ThreadInfo>>,
    groups: &ProcessorGroups,
    diags: &mut Vec<AnalysisDiagnostic>,
) {
    let is = |c: ComponentInstanceIdx, want| instance.component(c).category == want;
    // Processor → (load, number of threads, whether a partition is among them)
    let mut load: std::collections::BTreeMap<ComponentInstanceIdx, (f64, usize, bool)> =
        std::collections::BTreeMap::new();
    for (key, threads) in threads {
        let Some(bound) = groups.resolved(key) else {
            continue;
        };
        // Up through partitions, each by its binding or else its parent.
        let mut at = Some(bound);
        for _ in 0..instance.component_count() {
            let Some(partition) = at.filter(|&c| is(c, ComponentCategory::VirtualProcessor)) else {
                break;
            };
            at = spar_hir_def::overlay::actual_processor_binding_with_overlay(
                instance, partition, None,
            )
            .or(instance.component(partition).parent);
        }
        if let Some(processor) = at.filter(|&c| is(c, ComponentCategory::Processor)) {
            let entry = load.entry(processor).or_default();
            entry.0 += (threads.iter())
                .map(|t| t.exec_ps as f64 / t.period_ps as f64)
                .sum::<f64>();
            entry.1 += threads.len();
            entry.2 |= bound != processor;
        }
    }
    for (processor, (load, count, partitions)) in load {
        if partitions && load > 1.0 + 1e-9 {
            diags.push(AnalysisDiagnostic {
                severity: Severity::Error,
                message: format!(
                    "processor '{}' is overloaded: utilization {:.1}% by the {count} threads of \
                     all its partitions (bound is 100%)",
                    instance.component(processor).name,
                    load * 100.0,
                ),
                path: component_path(instance, processor),
                analysis: "scheduling".to_string(),
                data: None,
            });
        }
    }
}

/// Thread timing information extracted from properties.
struct ThreadInfo {
    #[allow(dead_code)]
    name: String,
    period_ps: u64,
    exec_ps: u64,
    #[allow(dead_code)]
    comp_idx: ComponentInstanceIdx,
}

/// Compute the RMA utilization bound: n(2^(1/n) - 1).
///
/// For n=1: 1.0, n=2: ~0.828, ..., converges to ln(2) ≈ 0.693.
fn rma_utilization_bound(n: usize) -> f64 {
    if n == 0 {
        return 1.0;
    }
    let n_f = n as f64;
    n_f * (2.0_f64.powf(1.0 / n_f) - 1.0)
}

/// Find the path to a processor component by name for diagnostic reporting.
fn find_processor_path(instance: &SystemInstance, name: &str) -> Vec<String> {
    for (idx, comp) in instance.all_components() {
        if comp.name.as_str().eq_ignore_ascii_case(name) {
            return component_path(instance, idx);
        }
    }
    vec![name.to_string()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use la_arena::Arena;
    use rustc_hash::FxHashMap;
    use spar_hir_def::instance::*;
    use spar_hir_def::name::{Name, PropertyRef};
    use spar_hir_def::properties::{PropertyMap, PropertyValue};

    struct TestBuilder {
        components: Arena<ComponentInstance>,
        features: Arena<FeatureInstance>,
        connections: Arena<ConnectionInstance>,
        property_maps: FxHashMap<ComponentInstanceIdx, PropertyMap>,
    }

    impl TestBuilder {
        fn new() -> Self {
            Self {
                components: Arena::default(),
                features: Arena::default(),
                connections: Arena::default(),
                property_maps: FxHashMap::default(),
            }
        }

        fn add_component(
            &mut self,
            name: &str,
            category: ComponentCategory,
            parent: Option<ComponentInstanceIdx>,
        ) -> ComponentInstanceIdx {
            self.components.alloc(ComponentInstance {
                name: Name::new(name),
                category,
                type_name: Name::new(name),
                impl_name: Some(Name::new("impl")),
                package: Name::new("Pkg"),
                parent,
                children: Vec::new(),
                features: Vec::new(),
                connections: Vec::new(),
                flows: Vec::new(),
                modes: Vec::new(),
                mode_transitions: Vec::new(),
                array_index: None,
                in_modes: Vec::new(),
            })
        }

        fn set_children(
            &mut self,
            parent: ComponentInstanceIdx,
            children: Vec<ComponentInstanceIdx>,
        ) {
            self.components[parent].children = children;
        }

        fn set_property(&mut self, comp: ComponentInstanceIdx, set: &str, name: &str, value: &str) {
            let map = self.property_maps.entry(comp).or_default();
            map.add(PropertyValue {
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

        fn build(self, root: ComponentInstanceIdx) -> SystemInstance {
            SystemInstance {
                root,
                components: self.components,
                features: self.features,
                connections: self.connections,
                flow_instances: Arena::default(),
                end_to_end_flows: Arena::default(),
                mode_instances: Arena::default(),
                mode_transition_instances: Arena::default(),
                diagnostics: Vec::new(),
                property_maps: self.property_maps,
                feature_property_maps: Default::default(),
                connection_property_maps: Default::default(),
                emv2_models: Default::default(),
                semantic_connections: Vec::new(),
                system_operation_modes: Vec::new(),
            }
        }
    }

    #[test]
    fn rma_bound_values() {
        // n=1 should be 1.0
        assert!((rma_utilization_bound(1) - 1.0).abs() < 0.001);
        // n=2 should be ~0.828
        assert!((rma_utilization_bound(2) - 0.828).abs() < 0.01);
        // Large n converges to ln(2) ≈ 0.693
        assert!((rma_utilization_bound(100) - 0.693).abs() < 0.01);
    }

    #[test]
    fn schedulable_system_info_only() {
        // Two threads with low utilization bound to cpu1
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        let t2 = b.add_component("t2", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1, t2]);

        // t1: period=10ms, exec=1ms -> U=0.1
        b.set_property(t1, "Timing_Properties", "Period", "10 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "1 ms");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        // t2: period=20ms, exec=2ms -> U=0.1
        b.set_property(t2, "Timing_Properties", "Period", "20 ms");
        b.set_property(t2, "Timing_Properties", "Compute_Execution_Time", "2 ms");
        b.set_property(
            t2,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        // Total U = 0.2, well under RMA bound of 0.828 for 2 tasks
        let errors: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .collect();
        assert!(
            errors.is_empty(),
            "schedulable system should have no errors: {:?}",
            errors
        );

        let infos: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Info && d.message.contains("utilization"))
            .collect();
        assert!(
            !infos.is_empty(),
            "should report utilization info: {:?}",
            diags
        );
        assert!(
            infos[0].message.contains("20.0%"),
            "utilization should be 20%: {}",
            infos[0].message
        );
    }

    #[test]
    fn overloaded_processor_error() {
        // Threads whose combined execution exceeds period -> U > 1.0
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        let t2 = b.add_component("t2", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1, t2]);

        // t1: period=10ms, exec=8ms -> U=0.8
        b.set_property(t1, "Timing_Properties", "Period", "10 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "8 ms");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        // t2: period=10ms, exec=5ms -> U=0.5
        // Total: 1.3 > 1.0
        b.set_property(t2, "Timing_Properties", "Period", "10 ms");
        b.set_property(t2, "Timing_Properties", "Compute_Execution_Time", "5 ms");
        b.set_property(
            t2,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let errors: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .collect();
        assert_eq!(errors.len(), 1, "should have 1 overload error: {:?}", diags);
        assert!(
            errors[0].message.contains("overloaded"),
            "error should mention overload: {}",
            errors[0].message
        );
    }

    #[test]
    fn thread_missing_period_warns() {
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![proc]);
        b.set_children(proc, vec![t1]);

        // Only set execution time, no period
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "1 ms");

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let period_warns: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Warning && d.message.contains("Period"))
            .collect();
        assert_eq!(
            period_warns.len(),
            1,
            "should warn about missing Period: {:?}",
            diags
        );
    }

    #[test]
    fn thread_missing_binding_warns() {
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![proc]);
        b.set_children(proc, vec![t1]);

        b.set_property(t1, "Timing_Properties", "Period", "10 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "1 ms");
        // No processor binding

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let binding_warns: Vec<_> = diags
            .iter()
            .filter(|d| {
                d.severity == Severity::Warning && d.message.contains("Actual_Processor_Binding")
            })
            .collect();
        assert_eq!(
            binding_warns.len(),
            1,
            "should warn about missing binding: {:?}",
            diags
        );
    }

    #[test]
    fn range_execution_time_uses_worst_case() {
        // Compute_Execution_Time as range "1 ms .. 5 ms" should use 5ms
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1]);

        b.set_property(t1, "Timing_Properties", "Period", "10 ms");
        b.set_property(
            t1,
            "Timing_Properties",
            "Compute_Execution_Time",
            "1 ms .. 5 ms",
        );
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        // U = 5/10 = 0.5 = 50%
        let infos: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Info && d.message.contains("utilization"))
            .collect();
        assert!(!infos.is_empty(), "should report utilization: {:?}", diags);
        assert!(
            infos[0].message.contains("50.0%"),
            "should be 50%: {}",
            infos[0].message
        );
    }

    #[test]
    fn modal_awareness_diagnostic_when_soms_present() {
        // STPA-REQ-017: When SOMs exist, analysis should note it used default values
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1]);

        b.set_property(t1, "Timing_Properties", "Period", "10 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "1 ms");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        // Build with SOMs present
        let mut inst = b.build(root);
        inst.system_operation_modes = vec![
            spar_hir_def::instance::SystemOperationMode {
                name: "nominal".to_string(),
                mode_selections: Vec::new(),
            },
            spar_hir_def::instance::SystemOperationMode {
                name: "degraded".to_string(),
                mode_selections: Vec::new(),
            },
        ];

        let diags = SchedulingAnalysis.analyze(&inst);

        let modal_diags: Vec<_> = diags
            .iter()
            .filter(|d| d.message.contains("system operation mode"))
            .collect();
        assert_eq!(
            modal_diags.len(),
            1,
            "should emit exactly one modal awareness diagnostic: {:?}",
            diags
        );
        assert_eq!(modal_diags[0].severity, Severity::Info);
        assert!(
            modal_diags[0]
                .message
                .contains("2 system operation mode(s)"),
            "should mention count of SOMs: {}",
            modal_diags[0].message
        );
        assert!(
            modal_diags[0].message.contains("default property values"),
            "should mention default values: {}",
            modal_diags[0].message
        );
    }

    #[test]
    fn no_modal_diagnostic_without_soms() {
        // When no SOMs exist, no modal awareness diagnostic should be emitted
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1]);

        b.set_property(t1, "Timing_Properties", "Period", "10 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "1 ms");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let modal_diags: Vec<_> = diags
            .iter()
            .filter(|d| d.message.contains("system operation mode"))
            .collect();
        assert!(
            modal_diags.is_empty(),
            "should not emit modal diagnostic without SOMs: {:?}",
            modal_diags
        );
    }

    // ── Per-SOM scheduling tests ──────────────────────────────────

    #[test]
    fn per_som_scheduling_different_utilization_per_mode() {
        // Two threads bound to the same processor, but each active in a different mode.
        // In "fast" mode: only t_fast is active -> U = 8/10 = 80%
        // In "slow" mode: only t_slow is active -> U = 2/10 = 20%
        use crate::ModalAnalysis;

        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t_fast = b.add_component("t_fast", ComponentCategory::Thread, Some(proc));
        let t_slow = b.add_component("t_slow", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t_fast, t_slow]);

        // Mark t_fast as active only in "fast" mode.
        b.components[t_fast].in_modes = vec![Name::new("fast")];
        // Mark t_slow as active only in "slow" mode.
        b.components[t_slow].in_modes = vec![Name::new("slow")];

        // t_fast: period=10ms, exec=8ms -> U=0.8
        b.set_property(t_fast, "Timing_Properties", "Period", "10 ms");
        b.set_property(
            t_fast,
            "Timing_Properties",
            "Compute_Execution_Time",
            "8 ms",
        );
        b.set_property(
            t_fast,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        // t_slow: period=10ms, exec=2ms -> U=0.2
        b.set_property(t_slow, "Timing_Properties", "Period", "10 ms");
        b.set_property(
            t_slow,
            "Timing_Properties",
            "Compute_Execution_Time",
            "2 ms",
        );
        b.set_property(
            t_slow,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        // Create mode instances on `proc` (the parent of the threads).
        let mut inst = b.build(root);
        let fast_mode = inst.mode_instances.alloc(ModeInstance {
            name: Name::new("fast"),
            is_initial: true,
            owner: proc,
        });
        let slow_mode = inst.mode_instances.alloc(ModeInstance {
            name: Name::new("slow"),
            is_initial: false,
            owner: proc,
        });
        inst.components[proc].modes = vec![fast_mode, slow_mode];

        // Create SOMs.
        let som_fast = SystemOperationMode {
            name: "fast".to_string(),
            mode_selections: vec![(proc, fast_mode)],
        };
        let som_slow = SystemOperationMode {
            name: "slow".to_string(),
            mode_selections: vec![(proc, slow_mode)],
        };

        // In "fast" mode: t_fast is active with U=80%.
        let diags_fast = SchedulingAnalysis.analyze_in_mode(&inst, &som_fast);
        let util_fast: Vec<_> = diags_fast
            .iter()
            .filter(|d| d.severity == Severity::Info && d.message.contains("utilization"))
            .collect();
        assert!(
            !util_fast.is_empty(),
            "should report utilization in fast mode: {:?}",
            diags_fast
        );
        assert!(
            util_fast[0].message.contains("80.0%"),
            "fast mode should be 80%: {}",
            util_fast[0].message
        );

        // In "slow" mode: t_slow is active with U=20%.
        let diags_slow = SchedulingAnalysis.analyze_in_mode(&inst, &som_slow);
        let util_slow: Vec<_> = diags_slow
            .iter()
            .filter(|d| d.severity == Severity::Info && d.message.contains("utilization"))
            .collect();
        assert!(
            !util_slow.is_empty(),
            "should report utilization in slow mode: {:?}",
            diags_slow
        );
        assert!(
            util_slow[0].message.contains("20.0%"),
            "slow mode should be 20%: {}",
            util_slow[0].message
        );
    }

    #[test]
    fn per_som_non_modal_thread_included_in_all_soms() {
        // A non-modal thread (empty in_modes) should be included in every SOM.
        use crate::ModalAnalysis;

        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t_always = b.add_component("t_always", ComponentCategory::Thread, Some(proc));
        let t_fast = b.add_component("t_fast", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t_always, t_fast]);

        // t_always is non-modal (empty in_modes).
        // t_fast is active only in "fast" mode.
        b.components[t_fast].in_modes = vec![Name::new("fast")];

        // t_always: period=10ms, exec=1ms -> U=0.1
        b.set_property(t_always, "Timing_Properties", "Period", "10 ms");
        b.set_property(
            t_always,
            "Timing_Properties",
            "Compute_Execution_Time",
            "1 ms",
        );
        b.set_property(
            t_always,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        // t_fast: period=10ms, exec=4ms -> U=0.4
        b.set_property(t_fast, "Timing_Properties", "Period", "10 ms");
        b.set_property(
            t_fast,
            "Timing_Properties",
            "Compute_Execution_Time",
            "4 ms",
        );
        b.set_property(
            t_fast,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let mut inst = b.build(root);
        let fast_mode = inst.mode_instances.alloc(ModeInstance {
            name: Name::new("fast"),
            is_initial: true,
            owner: proc,
        });
        let slow_mode = inst.mode_instances.alloc(ModeInstance {
            name: Name::new("slow"),
            is_initial: false,
            owner: proc,
        });
        inst.components[proc].modes = vec![fast_mode, slow_mode];

        let som_fast = SystemOperationMode {
            name: "fast".to_string(),
            mode_selections: vec![(proc, fast_mode)],
        };
        let som_slow = SystemOperationMode {
            name: "slow".to_string(),
            mode_selections: vec![(proc, slow_mode)],
        };

        // In "fast" mode: t_always (0.1) + t_fast (0.4) = 50%.
        let diags_fast = SchedulingAnalysis.analyze_in_mode(&inst, &som_fast);
        let util_fast: Vec<_> = diags_fast
            .iter()
            .filter(|d| d.severity == Severity::Info && d.message.contains("utilization"))
            .collect();
        assert!(
            !util_fast.is_empty() && util_fast[0].message.contains("50.0%"),
            "fast mode should be 50%: {:?}",
            diags_fast
        );

        // In "slow" mode: only t_always (0.1) = 10%.
        let diags_slow = SchedulingAnalysis.analyze_in_mode(&inst, &som_slow);
        let util_slow: Vec<_> = diags_slow
            .iter()
            .filter(|d| d.severity == Severity::Info && d.message.contains("utilization"))
            .collect();
        assert!(
            !util_slow.is_empty() && util_slow[0].message.contains("10.0%"),
            "slow mode should be 10%: {:?}",
            diags_slow
        );
    }

    #[test]
    fn per_som_unbound_threads_are_not_a_processor() {
        // A thread with timing but no Actual_Processor_Binding goes in the
        // UNBOUND group, which per-mode scheduling must skip. Scheduling it
        // reports a "processor '__unbound__'" that does not exist.
        use crate::ModalAnalysis;

        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t = b.add_component("t", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![proc]);
        b.set_children(proc, vec![t]);
        b.set_property(t, "Timing_Properties", "Period", "10 ms");
        b.set_property(t, "Timing_Properties", "Compute_Execution_Time", "2 ms");
        let inst = b.build(root);

        let som = SystemOperationMode {
            name: "only".to_string(),
            mode_selections: vec![],
        };
        let diags = SchedulingAnalysis.analyze_in_mode(&inst, &som);
        assert!(
            !diags.iter().any(|d| d.message.contains(UNBOUND)),
            "unbound threads must not be scheduled as a processor: {diags:?}"
        );
    }

    // ── STPA-REQ-013: Execution time range validation ─────────────

    #[test]
    fn exec_time_min_greater_than_max_errors() {
        // STPA-REQ-013: min > max in Compute_Execution_Time range
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![proc]);
        b.set_children(proc, vec![t1]);

        b.set_property(t1, "Timing_Properties", "Period", "10 ms");
        // min (5ms) > max (1ms) — inverted range
        b.set_property(
            t1,
            "Timing_Properties",
            "Compute_Execution_Time",
            "5 ms .. 1 ms",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let range_errors: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Error && d.message.contains("min"))
            .collect();
        assert_eq!(
            range_errors.len(),
            1,
            "should error on inverted range: {:?}",
            diags
        );
        assert!(
            range_errors[0].message.contains("5.000 ms"),
            "should show min value: {}",
            range_errors[0].message
        );
        assert!(
            range_errors[0].message.contains("1.000 ms"),
            "should show max value: {}",
            range_errors[0].message
        );
    }

    #[test]
    fn exec_time_max_exceeds_period_errors() {
        // STPA-REQ-013: max execution time > period
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![proc]);
        b.set_children(proc, vec![t1]);

        b.set_property(t1, "Timing_Properties", "Period", "10 ms");
        // exec max = 15ms > period = 10ms
        b.set_property(
            t1,
            "Timing_Properties",
            "Compute_Execution_Time",
            "1 ms .. 15 ms",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let period_errors: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Error && d.message.contains("exceeds period"))
            .collect();
        assert_eq!(
            period_errors.len(),
            1,
            "should error on exec > period: {:?}",
            diags
        );
    }

    #[test]
    fn exec_time_valid_range_no_error() {
        // STPA-REQ-013: valid range (1ms..5ms with period 10ms) should not produce range errors
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1]);

        b.set_property(t1, "Timing_Properties", "Period", "10 ms");
        b.set_property(
            t1,
            "Timing_Properties",
            "Compute_Execution_Time",
            "1 ms .. 5 ms",
        );
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let range_errors: Vec<_> = diags
            .iter()
            .filter(|d| {
                d.severity == Severity::Error
                    && (d.message.contains("min") || d.message.contains("exceeds period"))
            })
            .collect();
        assert!(
            range_errors.is_empty(),
            "valid range should not produce errors: {:?}",
            range_errors
        );
    }

    // ── STPA-REQ-008: Deadline property validation ─────────────────

    #[test]
    fn missing_deadline_property_info() {
        // STPA-REQ-008: Thread with Period but no Deadline should emit Info
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![proc]);
        b.set_children(proc, vec![t1]);

        b.set_property(t1, "Timing_Properties", "Period", "10 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "1 ms");

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let deadline_diags: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Info && d.message.contains("Deadline"))
            .collect();
        assert_eq!(
            deadline_diags.len(),
            1,
            "should info about missing Deadline: {:?}",
            diags
        );
        assert!(
            deadline_diags[0].message.contains("implicit deadline"),
            "should mention implicit deadline: {}",
            deadline_diags[0].message
        );
    }

    #[test]
    fn explicit_deadline_no_info() {
        // STPA-REQ-008: Thread with both Period and Deadline should not emit Deadline info
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1]);

        b.set_property(t1, "Timing_Properties", "Period", "10 ms");
        b.set_property(t1, "Timing_Properties", "Deadline", "8 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "1 ms");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let deadline_diags: Vec<_> = diags
            .iter()
            .filter(|d| d.message.contains("Deadline") && d.message.contains("implicit"))
            .collect();
        assert!(
            deadline_diags.is_empty(),
            "explicit Deadline should suppress info: {:?}",
            deadline_diags
        );
    }

    // ── STPA-REQ-001: RMA vs EDF cross-check ──────────────────────

    #[test]
    fn rma_edf_cross_check_diagnostic() {
        // STPA-REQ-001: When utilization exceeds RMA bound but is under 100%,
        // the cross-check should suggest EDF
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        let t2 = b.add_component("t2", ComponentCategory::Thread, Some(proc));
        let t3 = b.add_component("t3", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1, t2, t3]);

        // 3 threads each at U=0.30 -> total 0.90 > RMA bound 0.780 but < 1.0
        for t in [t1, t2, t3] {
            b.set_property(t, "Timing_Properties", "Period", "10 ms");
            b.set_property(t, "Timing_Properties", "Compute_Execution_Time", "3 ms");
            b.set_property(
                t,
                "Deployment_Properties",
                "Actual_Processor_Binding",
                "reference (cpu1)",
            );
        }

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let cross_check: Vec<_> = diags
            .iter()
            .filter(|d| d.message.contains("cross-check") && d.message.contains("EDF"))
            .collect();
        assert_eq!(
            cross_check.len(),
            1,
            "should emit RMA/EDF cross-check: {:?}",
            diags
        );
        assert_eq!(cross_check[0].severity, Severity::Info);
    }

    #[test]
    fn rma_edf_no_cross_check_when_schedulable() {
        // When U is within RMA bound, no cross-check needed
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1]);

        b.set_property(t1, "Timing_Properties", "Period", "10 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "1 ms");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let cross_check: Vec<_> = diags
            .iter()
            .filter(|d| d.message.contains("cross-check"))
            .collect();
        assert!(
            cross_check.is_empty(),
            "schedulable system needs no cross-check: {:?}",
            cross_check
        );
    }

    // ── STPA-REQ-003: Sensitivity analysis ─────────────────────────

    #[test]
    fn sensitivity_warning_thin_rma_margin() {
        // STPA-REQ-003: System with U near RMA bound should warn about sensitivity
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1]);

        // Single task: RMA bound = 1.0 (100%), U = 0.95 (95%)
        // After +10%: U = 1.045 > 1.0 -> sensitivity warning for EDF
        b.set_property(t1, "Timing_Properties", "Period", "100 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "95 ms");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let sensitivity: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Warning && d.message.contains("sensitivity"))
            .collect();
        assert!(
            !sensitivity.is_empty(),
            "should warn about thin margin: {:?}",
            diags
        );
    }

    #[test]
    fn no_sensitivity_warning_for_ample_margin() {
        // STPA-REQ-003: System with ample margin should not trigger sensitivity warning
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1]);

        // Single task: U = 10%, +10% = 11% — still well within bounds
        b.set_property(t1, "Timing_Properties", "Period", "100 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "10 ms");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let sensitivity: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Warning && d.message.contains("sensitivity"))
            .collect();
        assert!(
            sensitivity.is_empty(),
            "ample margin should not trigger sensitivity: {:?}",
            sensitivity
        );
    }

    // ── STPA-REQ-021: Clock drift advisory ─────────────────────────

    #[test]
    fn clock_drift_advisory_high_utilization() {
        // STPA-REQ-021: Advisory when utilization > 80%
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1]);

        // U = 85%
        b.set_property(t1, "Timing_Properties", "Period", "100 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "85 ms");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let drift: Vec<_> = diags
            .iter()
            .filter(|d| d.message.contains("clock drift"))
            .collect();
        assert_eq!(
            drift.len(),
            1,
            "should emit clock drift advisory at 85%: {:?}",
            diags
        );
        assert_eq!(drift[0].severity, Severity::Info);
    }

    #[test]
    fn no_clock_drift_advisory_low_utilization() {
        // No clock drift advisory at low utilization
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1]);

        // U = 20%
        b.set_property(t1, "Timing_Properties", "Period", "100 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "20 ms");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let drift: Vec<_> = diags
            .iter()
            .filter(|d| d.message.contains("clock drift"))
            .collect();
        assert!(
            drift.is_empty(),
            "low utilization should not trigger drift advisory: {:?}",
            drift
        );
    }

    // ── STPA-REQ-022: Interrupt overhead advisory ──────────────────

    #[test]
    fn interrupt_overhead_advisory_no_properties() {
        // STPA-REQ-022: Warn when no Context_Switch_Time/Interrupt_Overhead set
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1]);

        b.set_property(t1, "Timing_Properties", "Period", "10 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "1 ms");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let overhead: Vec<_> = diags
            .iter()
            .filter(|d| d.message.contains("Context_Switch_Time"))
            .collect();
        assert_eq!(
            overhead.len(),
            1,
            "should advisory about missing overhead: {:?}",
            diags
        );
        assert_eq!(overhead[0].severity, Severity::Info);
    }

    #[test]
    fn no_interrupt_overhead_advisory_with_property() {
        // STPA-REQ-022: No advisory when Context_Switch_Time is set
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1]);

        b.set_property(t1, "Timing_Properties", "Period", "10 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "1 ms");
        b.set_property(t1, "Timing_Properties", "Context_Switch_Time", "50 us");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let overhead: Vec<_> = diags
            .iter()
            .filter(|d| d.message.contains("Context_Switch_Time") && d.message.contains("overhead"))
            .collect();
        assert!(
            overhead.is_empty(),
            "Context_Switch_Time set — no advisory: {:?}",
            overhead
        );
    }

    // ── STPA-REQ-023: Resource contention / priority inversion ─────

    #[test]
    fn priority_inversion_advisory_no_protocol() {
        // STPA-REQ-023: Warn when multiple threads on same processor without Priority
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        let t2 = b.add_component("t2", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1, t2]);

        for t in [t1, t2] {
            b.set_property(t, "Timing_Properties", "Period", "10 ms");
            b.set_property(t, "Timing_Properties", "Compute_Execution_Time", "1 ms");
            b.set_property(
                t,
                "Deployment_Properties",
                "Actual_Processor_Binding",
                "reference (cpu1)",
            );
        }

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let pi_diags: Vec<_> = diags
            .iter()
            .filter(|d| d.message.contains("priority inversion"))
            .collect();
        assert_eq!(
            pi_diags.len(),
            1,
            "should advisory about priority inversion: {:?}",
            diags
        );
        assert_eq!(pi_diags[0].severity, Severity::Info);
    }

    #[test]
    fn no_priority_inversion_advisory_with_priority() {
        // STPA-REQ-023: No advisory when Priority property is set
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        let t2 = b.add_component("t2", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1, t2]);

        for (i, t) in [t1, t2].iter().enumerate() {
            b.set_property(*t, "Timing_Properties", "Period", "10 ms");
            b.set_property(*t, "Timing_Properties", "Compute_Execution_Time", "1 ms");
            b.set_property(
                *t,
                "Deployment_Properties",
                "Actual_Processor_Binding",
                "reference (cpu1)",
            );
            b.set_property(
                *t,
                "Deployment_Properties",
                "Priority",
                &format!("{}", i + 1),
            );
        }

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let pi_diags: Vec<_> = diags
            .iter()
            .filter(|d| d.message.contains("priority inversion"))
            .collect();
        assert!(
            pi_diags.is_empty(),
            "Priority set — no advisory: {:?}",
            pi_diags
        );
    }

    #[test]
    fn utilization_above_rma_bound_but_under_100() {
        // 3 threads each with U=0.30 -> total 0.90 > RMA bound 0.780 for n=3, but < 1.0
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        let t2 = b.add_component("t2", ComponentCategory::Thread, Some(proc));
        let t3 = b.add_component("t3", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1, t2, t3]);

        for t in [t1, t2, t3] {
            b.set_property(t, "Timing_Properties", "Period", "10 ms");
            b.set_property(t, "Timing_Properties", "Compute_Execution_Time", "3 ms");
            b.set_property(
                t,
                "Deployment_Properties",
                "Actual_Processor_Binding",
                "reference (cpu1)",
            );
        }

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        // U = 0.9, RMA bound for 3 tasks ≈ 0.780
        let errors: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .collect();
        assert!(
            errors.is_empty(),
            "should not be error (U < 1.0): {:?}",
            errors
        );

        let warnings: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Warning && d.message.contains("RMA bound"))
            .collect();
        assert_eq!(
            warnings.len(),
            1,
            "should warn about exceeding RMA bound: {:?}",
            diags
        );
    }

    // ── Boundary tests for utilization thresholds ─────────────────

    #[test]
    fn utilization_exactly_at_rma_bound_no_warning() {
        // 2 threads: RMA bound for n=2 is ~82.8%. Set U = 82.8% exactly.
        // Should NOT trigger "exceeds RMA bound" warning — kills `>` → `>=` mutant.
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        let t2 = b.add_component("t2", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1, t2]);

        // For n=2, RMA bound = 2*(2^(1/2) - 1) ≈ 0.8284.
        // Use period=10000, exec=4142 for each thread -> U = 2*(4142/10000) = 0.8284
        b.set_property(t1, "Timing_Properties", "Period", "10000 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "4142 ms");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        b.set_property(t2, "Timing_Properties", "Period", "10000 ms");
        b.set_property(t2, "Timing_Properties", "Compute_Execution_Time", "4142 ms");
        b.set_property(
            t2,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        // U = 0.8284 ≈ RMA bound. The code uses `>`, so exactly at bound should NOT warn.
        let rma_warnings: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Warning && d.message.contains("exceeds RMA bound"))
            .collect();
        assert!(
            rma_warnings.is_empty(),
            "utilization at RMA bound should not trigger warning: {:?}",
            rma_warnings
        );

        // Should NOT be error either
        let errors: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Error && d.message.contains("overloaded"))
            .collect();
        assert!(
            errors.is_empty(),
            "utilization at 82.8% should not be error: {:?}",
            errors
        );
    }

    #[test]
    fn utilization_exactly_at_100_percent_is_error_boundary() {
        // U = 1.0 exactly should NOT be "overloaded" (code uses `> 1.0`).
        // Kills `>` → `>=` mutant on the utilization > 1.0 check.
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1]);

        // Single thread: U = 10/10 = 1.0 exactly
        b.set_property(t1, "Timing_Properties", "Period", "10 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "10 ms");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        // U = 1.0, code checks `> 1.0` for overload, so 1.0 is NOT overloaded
        let errors: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Error && d.message.contains("overloaded"))
            .collect();
        assert!(
            errors.is_empty(),
            "U=1.0 exactly should not be overloaded (only >1.0): {:?}",
            errors
        );

        // For n=1, RMA bound = 1.0, and U = 1.0, so `utilization > rma_bound` is false.
        // Therefore no RMA warning either.
        let rma_warns: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Warning && d.message.contains("exceeds RMA bound"))
            .collect();
        assert!(
            rma_warns.is_empty(),
            "U=1.0 with n=1 (RMA bound=1.0) should not warn: {:?}",
            rma_warns
        );
    }

    #[test]
    fn utilization_just_over_100_percent_is_overloaded() {
        // U just above 1.0 should produce overloaded error.
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1]);

        // Single thread: U = 11/10 = 1.1 > 1.0
        b.set_property(t1, "Timing_Properties", "Period", "10 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "11 ms");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let errors: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Error && d.message.contains("overloaded"))
            .collect();
        assert_eq!(errors.len(), 1, "U=1.1 should be overloaded: {:?}", diags);
    }

    #[test]
    fn utilization_between_rma_and_100_is_uncertain() {
        // U above RMA bound but below 1.0: should warn (uncertain) but NOT error
        // Use n=2, RMA bound ≈ 0.828
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        let t2 = b.add_component("t2", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1, t2]);

        // Each thread: U = 4.5/10 = 0.45, total = 0.90 > 0.828, < 1.0
        b.set_property(t1, "Timing_Properties", "Period", "10 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "4500 us");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        b.set_property(t2, "Timing_Properties", "Period", "10 ms");
        b.set_property(t2, "Timing_Properties", "Compute_Execution_Time", "4500 us");
        b.set_property(
            t2,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        // Should warn about RMA but NOT error
        let errors: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Error && d.message.contains("overloaded"))
            .collect();
        assert!(
            errors.is_empty(),
            "U=0.90 should not be overloaded: {:?}",
            errors
        );

        let rma_warns: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Warning && d.message.contains("exceeds RMA bound"))
            .collect();
        assert_eq!(
            rma_warns.len(),
            1,
            "U=0.90 > RMA bound 0.828 should warn: {:?}",
            diags
        );
    }

    #[test]
    fn sensitivity_rma_boundary_crossing() {
        // Nominal U at RMA bound, but +10% would cross it.
        // Kills `&&` → `||` in sensitivity condition.
        // Use n=2, RMA bound ≈ 0.828. Set U = 0.78 so +10% = 0.858 > 0.828.
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        let t2 = b.add_component("t2", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1, t2]);

        // Each thread: U = 3.9/10 = 0.39, total = 0.78 <= RMA bound 0.828
        // +10%: 0.858 > 0.828
        b.set_property(t1, "Timing_Properties", "Period", "10 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "3900 us");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        b.set_property(t2, "Timing_Properties", "Period", "10 ms");
        b.set_property(t2, "Timing_Properties", "Compute_Execution_Time", "3900 us");
        b.set_property(
            t2,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        // The sensitivity check should fire: nominal <= rma_bound AND perturbed > rma_bound
        let sensitivity: Vec<_> = diags
            .iter()
            .filter(|d| {
                d.severity == Severity::Warning
                    && d.message.contains("sensitivity")
                    && d.message.contains("RMA bound")
            })
            .collect();
        assert_eq!(
            sensitivity.len(),
            1,
            "should warn about thin RMA margin: {:?}",
            diags
        );
    }

    #[test]
    fn sensitivity_no_false_positive_when_both_sides_pass() {
        // Nominal U well below RMA, +10% still below RMA.
        // Sensitivity should NOT fire.
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        let t2 = b.add_component("t2", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1, t2]);

        // Each thread: U = 2/10 = 0.2, total = 0.4. +10% = 0.44, still << RMA 0.828
        b.set_property(t1, "Timing_Properties", "Period", "10 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "2 ms");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        b.set_property(t2, "Timing_Properties", "Period", "10 ms");
        b.set_property(t2, "Timing_Properties", "Compute_Execution_Time", "2 ms");
        b.set_property(
            t2,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let sensitivity: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Warning && d.message.contains("sensitivity"))
            .collect();
        assert!(
            sensitivity.is_empty(),
            "ample margin should not trigger sensitivity: {:?}",
            sensitivity
        );
    }

    #[test]
    fn sensitivity_edf_boundary_crossing() {
        // Nominal U <= 1.0 but +10% > 1.0.
        // Should trigger "critically thin timing margins" warning.
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1]);

        // U = 92/100 = 0.92. +10% = 1.012 > 1.0
        b.set_property(t1, "Timing_Properties", "Period", "100 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "92 ms");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let critical_sensitivity: Vec<_> = diags
            .iter()
            .filter(|d| {
                d.severity == Severity::Warning
                    && d.message.contains("sensitivity")
                    && d.message.contains("100% utilization")
            })
            .collect();
        assert_eq!(
            critical_sensitivity.len(),
            1,
            "should warn about EDF boundary crossing: {:?}",
            diags
        );
    }

    #[test]
    fn utilization_arithmetic_correct_multi_rate() {
        // Multi-rate task set: verify utilization arithmetic
        // t1: 1ms/4ms = 0.25, t2: 2ms/5ms = 0.4, t3: 1ms/10ms = 0.1 -> total = 0.75
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        let t2 = b.add_component("t2", ComponentCategory::Thread, Some(proc));
        let t3 = b.add_component("t3", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1, t2, t3]);

        b.set_property(t1, "Timing_Properties", "Period", "4 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "1 ms");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        b.set_property(t2, "Timing_Properties", "Period", "5 ms");
        b.set_property(t2, "Timing_Properties", "Compute_Execution_Time", "2 ms");
        b.set_property(
            t2,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        b.set_property(t3, "Timing_Properties", "Period", "10 ms");
        b.set_property(t3, "Timing_Properties", "Compute_Execution_Time", "1 ms");
        b.set_property(
            t3,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        // U = 0.25 + 0.4 + 0.1 = 0.75 (75.0%)
        let infos: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Info && d.message.contains("utilization:"))
            .collect();
        assert!(!infos.is_empty(), "should report utilization: {:?}", diags);
        assert!(
            infos[0].message.contains("75.0%"),
            "utilization should be 75.0%: {}",
            infos[0].message
        );

        // RMA bound for n=3 ≈ 78.0%. 75% < 78% so no warning.
        let rma_warns: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Warning && d.message.contains("exceeds RMA bound"))
            .collect();
        assert!(
            rma_warns.is_empty(),
            "75% < RMA bound should not warn: {:?}",
            rma_warns
        );
    }

    // ── Mutant-killing boundary tests ─────────────────────────────

    #[test]
    fn exec_time_max_equals_period_no_error() {
        // Line ~97: `max_ps > period` — when max_ps == period exactly,
        // no "exceeds period" error should fire.  Kills `>` → `>=` mutant.
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1]);

        // max exec time == period (both 10 ms)
        b.set_property(t1, "Timing_Properties", "Period", "10 ms");
        b.set_property(
            t1,
            "Timing_Properties",
            "Compute_Execution_Time",
            "1 ms .. 10 ms",
        );
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let exceeds_period: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Error && d.message.contains("exceeds period"))
            .collect();
        assert!(
            exceeds_period.is_empty(),
            "max_ps == period should NOT produce 'exceeds period' error: {:?}",
            exceeds_period
        );
    }

    #[test]
    fn sensitivity_perturbed_exactly_at_rma_bound_no_warning() {
        // Line ~265: `perturbed_util > rma_bound` — when perturbed == rma_bound
        // exactly, the sensitivity warning should NOT fire.
        // Kills `>` → `>=` mutant on perturbed_util > rma_bound.
        //
        // For n=1, RMA bound = 1.0.  We need nominal_util <= 1.0 and
        // perturbed_util (nominal * 1.1) == 1.0 exactly.
        // nominal_util = 1.0 / 1.1 = 10/11.
        // Use period = 1100, exec = 1000 → U = 1000/1100 = 10/11 ≈ 0.90909...
        // perturbed = 10/11 * 1.1 = 10/11 * 11/10 = 1.0 exactly.
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1]);

        b.set_property(t1, "Timing_Properties", "Period", "1100 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "1000 ms");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        // The RMA sensitivity warning should NOT fire because perturbed == bound exactly
        let rma_sensitivity: Vec<_> = diags
            .iter()
            .filter(|d| {
                d.severity == Severity::Warning
                    && d.message.contains("sensitivity")
                    && d.message.contains("RMA bound")
            })
            .collect();
        assert!(
            rma_sensitivity.is_empty(),
            "perturbed_util == rma_bound should NOT trigger RMA sensitivity: {:?}",
            rma_sensitivity
        );

        // The EDF sensitivity warning should also NOT fire because perturbed == 1.0 exactly
        let edf_sensitivity: Vec<_> = diags
            .iter()
            .filter(|d| {
                d.severity == Severity::Warning
                    && d.message.contains("sensitivity")
                    && d.message.contains("100% utilization")
            })
            .collect();
        assert!(
            edf_sensitivity.is_empty(),
            "perturbed_util == 1.0 should NOT trigger EDF sensitivity: {:?}",
            edf_sensitivity
        );
    }

    #[test]
    fn clock_drift_exactly_at_80_percent_no_advisory() {
        // Line ~302: `nominal_util > 0.8` — when U == 0.8 exactly,
        // clock drift advisory should NOT fire.  Kills `>` → `>=` mutant.
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1]);

        // U = 80/100 = 0.8 exactly
        b.set_property(t1, "Timing_Properties", "Period", "100 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "80 ms");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let drift: Vec<_> = diags
            .iter()
            .filter(|d| d.message.contains("clock drift"))
            .collect();
        assert!(
            drift.is_empty(),
            "U == 0.8 exactly should NOT trigger clock drift advisory: {:?}",
            drift
        );
    }

    #[test]
    fn clock_drift_just_above_80_percent_fires() {
        // Companion to the above: U = 0.801 should fire the advisory.
        // Ensures the boundary is strict `>`.
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1]);

        // U = 801/1000 = 0.801
        b.set_property(t1, "Timing_Properties", "Period", "1000 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "801 ms");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let drift: Vec<_> = diags
            .iter()
            .filter(|d| d.message.contains("clock drift"))
            .collect();
        assert_eq!(
            drift.len(),
            1,
            "U = 0.801 should trigger clock drift advisory: {:?}",
            diags
        );
    }

    // ── OR-branch coverage for overhead property check (lines 323-328) ──

    #[test]
    fn overhead_suppressed_by_bare_context_switch_time() {
        // Line 326: `props.get("", "Context_Switch_Time")` — exercises the second
        // OR branch independently.  Kills `||` → `&&` mutant.
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1]);

        b.set_property(t1, "Timing_Properties", "Period", "10 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "1 ms");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );
        // Set bare (no property-set) Context_Switch_Time
        b.set_property(t1, "", "Context_Switch_Time", "50 us");

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let overhead: Vec<_> = diags
            .iter()
            .filter(|d| {
                d.message.contains("Context_Switch_Time")
                    && d.message.contains("overhead")
                    && d.message.contains("not")
            })
            .collect();
        assert!(
            overhead.is_empty(),
            "bare Context_Switch_Time should suppress overhead advisory: {:?}",
            overhead
        );
    }

    #[test]
    fn overhead_suppressed_by_spar_interrupt_overhead() {
        // Line 327: `props.get("SPAR_Properties", "Interrupt_Overhead")` — exercises
        // the third OR branch independently.  Kills `||` → `&&` mutant.
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1]);

        b.set_property(t1, "Timing_Properties", "Period", "10 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "1 ms");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );
        // Set SPAR_Properties::Interrupt_Overhead
        b.set_property(t1, "SPAR_Properties", "Interrupt_Overhead", "10 us");

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let overhead: Vec<_> = diags
            .iter()
            .filter(|d| {
                d.message.contains("Context_Switch_Time")
                    && d.message.contains("overhead")
                    && d.message.contains("not")
            })
            .collect();
        assert!(
            overhead.is_empty(),
            "SPAR_Properties::Interrupt_Overhead should suppress overhead advisory: {:?}",
            overhead
        );
    }

    #[test]
    fn overhead_suppressed_by_bare_interrupt_overhead() {
        // Line 328: `props.get("", "Interrupt_Overhead")` — exercises the fourth
        // OR branch independently.  Kills `||` → `&&` mutant.
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1]);

        b.set_property(t1, "Timing_Properties", "Period", "10 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "1 ms");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );
        // Set bare Interrupt_Overhead
        b.set_property(t1, "", "Interrupt_Overhead", "10 us");

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let overhead: Vec<_> = diags
            .iter()
            .filter(|d| {
                d.message.contains("Context_Switch_Time")
                    && d.message.contains("overhead")
                    && d.message.contains("not")
            })
            .collect();
        assert!(
            overhead.is_empty(),
            "bare Interrupt_Overhead should suppress overhead advisory: {:?}",
            overhead
        );
    }

    // ── OR-branch coverage for priority/protocol check (lines 353-358) ──

    // rivet: verifies REQ-RTA-PRIORITY-QUALIFIED-001
    #[test]
    fn priority_inversion_suppressed_by_qualified_thread_properties_priority() {
        // #529: `Thread_Properties::Priority` is the property's own name, so
        // it counts as a declared Priority just as the bare spelling does.
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        let t2 = b.add_component("t2", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1, t2]);

        for t in [t1, t2] {
            b.set_property(t, "Timing_Properties", "Period", "10 ms");
            b.set_property(t, "Timing_Properties", "Compute_Execution_Time", "1 ms");
            b.set_property(
                t,
                "Deployment_Properties",
                "Actual_Processor_Binding",
                "reference (cpu1)",
            );
        }
        b.set_property(t1, "Thread_Properties", "Priority", "1");

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let pi_diags: Vec<_> = diags
            .iter()
            .filter(|d| d.message.contains("priority inversion"))
            .collect();
        assert!(
            pi_diags.is_empty(),
            "Thread_Properties::Priority should suppress priority inversion advisory: {:?}",
            pi_diags
        );
    }

    #[test]
    fn priority_inversion_suppressed_by_bare_priority() {
        // Line 354: `props.get("", "Priority")` — exercises the second OR branch.
        // Kills `||` → `&&` mutant.
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        let t2 = b.add_component("t2", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1, t2]);

        for t in [t1, t2] {
            b.set_property(t, "Timing_Properties", "Period", "10 ms");
            b.set_property(t, "Timing_Properties", "Compute_Execution_Time", "1 ms");
            b.set_property(
                t,
                "Deployment_Properties",
                "Actual_Processor_Binding",
                "reference (cpu1)",
            );
        }
        // Set bare Priority (no property set qualifier) on one thread
        b.set_property(t1, "", "Priority", "1");

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let pi_diags: Vec<_> = diags
            .iter()
            .filter(|d| d.message.contains("priority inversion"))
            .collect();
        assert!(
            pi_diags.is_empty(),
            "bare Priority should suppress priority inversion advisory: {:?}",
            pi_diags
        );
    }

    #[test]
    fn priority_inversion_suppressed_by_qualified_concurrency_protocol() {
        // Line 355-357: `props.get("Deployment_Properties", "Concurrency_Control_Protocol")`
        // Exercises the third OR branch.  Kills `||` → `&&` mutant.
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        let t2 = b.add_component("t2", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1, t2]);

        for t in [t1, t2] {
            b.set_property(t, "Timing_Properties", "Period", "10 ms");
            b.set_property(t, "Timing_Properties", "Compute_Execution_Time", "1 ms");
            b.set_property(
                t,
                "Deployment_Properties",
                "Actual_Processor_Binding",
                "reference (cpu1)",
            );
        }
        // Set Deployment_Properties::Concurrency_Control_Protocol on one thread
        b.set_property(
            t1,
            "Deployment_Properties",
            "Concurrency_Control_Protocol",
            "Priority_Ceiling",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let pi_diags: Vec<_> = diags
            .iter()
            .filter(|d| d.message.contains("priority inversion"))
            .collect();
        assert!(
            pi_diags.is_empty(),
            "Deployment_Properties::Concurrency_Control_Protocol should suppress advisory: {:?}",
            pi_diags
        );
    }

    #[test]
    fn priority_inversion_suppressed_by_bare_concurrency_protocol() {
        // Line 358: `props.get("", "Concurrency_Control_Protocol")` — exercises
        // the fourth OR branch.  Kills `||` → `&&` mutant.
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        let t2 = b.add_component("t2", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1, t2]);

        for t in [t1, t2] {
            b.set_property(t, "Timing_Properties", "Period", "10 ms");
            b.set_property(t, "Timing_Properties", "Compute_Execution_Time", "1 ms");
            b.set_property(
                t,
                "Deployment_Properties",
                "Actual_Processor_Binding",
                "reference (cpu1)",
            );
        }
        // Set bare Concurrency_Control_Protocol on one thread
        b.set_property(t1, "", "Concurrency_Control_Protocol", "Priority_Ceiling");

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let pi_diags: Vec<_> = diags
            .iter()
            .filter(|d| d.message.contains("priority inversion"))
            .collect();
        assert!(
            pi_diags.is_empty(),
            "bare Concurrency_Control_Protocol should suppress advisory: {:?}",
            pi_diags
        );
    }

    // ── OR-branch coverage for `proc_name == "__unbound__" || threads.is_empty()` (line 250) ──

    #[test]
    fn sensitivity_skips_unbound_threads() {
        // Line 250: `proc_name == "__unbound__"` branch of the OR.
        // Unbound threads should not trigger sensitivity warnings.
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![proc]);
        b.set_children(proc, vec![t1]);

        // Thread with high utilization but no binding => goes to __unbound__
        b.set_property(t1, "Timing_Properties", "Period", "100 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "95 ms");

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let sensitivity: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Warning && d.message.contains("sensitivity"))
            .collect();
        assert!(
            sensitivity.is_empty(),
            "unbound threads should not trigger sensitivity: {:?}",
            sensitivity
        );
    }

    // ── Sensitivity: nominal already exceeds RMA, perturbed still does ──

    #[test]
    fn sensitivity_no_rma_warning_when_nominal_exceeds_rma() {
        // Line ~265: `nominal_util <= rma_bound && perturbed_util > rma_bound`
        // When nominal already exceeds RMA bound, the first conjunct is false,
        // so no RMA sensitivity warning fires.  Kills `&&` → `||` mutant.
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        let t2 = b.add_component("t2", ComponentCategory::Thread, Some(proc));
        let t3 = b.add_component("t3", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1, t2, t3]);

        // n=3, RMA bound ≈ 0.780.  U = 3 * (3/10) = 0.9 > 0.780.
        // Both nominal and perturbed exceed RMA; sensitivity should NOT fire.
        for t in [t1, t2, t3] {
            b.set_property(t, "Timing_Properties", "Period", "10 ms");
            b.set_property(t, "Timing_Properties", "Compute_Execution_Time", "3 ms");
            b.set_property(
                t,
                "Deployment_Properties",
                "Actual_Processor_Binding",
                "reference (cpu1)",
            );
        }

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let rma_sensitivity: Vec<_> = diags
            .iter()
            .filter(|d| {
                d.severity == Severity::Warning
                    && d.message.contains("sensitivity")
                    && d.message.contains("RMA bound")
            })
            .collect();
        assert!(
            rma_sensitivity.is_empty(),
            "nominal already exceeds RMA so sensitivity should NOT fire: {:?}",
            rma_sensitivity
        );
    }

    #[test]
    fn sensitivity_no_edf_warning_when_nominal_exceeds_100() {
        // Line ~283: `nominal_util <= 1.0 && perturbed_util > 1.0`
        // When nominal already > 1.0, the first conjunct is false,
        // so no EDF sensitivity warning fires.  Kills `&&` → `||` mutant.
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1]);

        // U = 11/10 = 1.1 > 1.0.  Perturbed = 1.21 > 1.0.
        // nominal already exceeds 1.0, so EDF sensitivity should NOT fire.
        b.set_property(t1, "Timing_Properties", "Period", "10 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "11 ms");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let edf_sensitivity: Vec<_> = diags
            .iter()
            .filter(|d| {
                d.severity == Severity::Warning
                    && d.message.contains("sensitivity")
                    && d.message.contains("100% utilization")
            })
            .collect();
        assert!(
            edf_sensitivity.is_empty(),
            "nominal > 1.0, so EDF sensitivity should NOT fire: {:?}",
            edf_sensitivity
        );
    }

    #[test]
    fn clock_drift_not_above_100_percent() {
        // Line ~302: `nominal_util > 0.8 && nominal_util <= 1.0`
        // When U > 1.0, the second conjunct is false, so no clock drift.
        // Kills `&&` → `||` mutant on the upper bound.
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu, proc]);
        b.set_children(proc, vec![t1]);

        // U = 11/10 = 1.1 > 1.0 — overloaded, clock drift should NOT fire
        b.set_property(t1, "Timing_Properties", "Period", "10 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "11 ms");
        b.set_property(
            t1,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        let inst = b.build(root);
        let diags = SchedulingAnalysis.analyze(&inst);

        let drift: Vec<_> = diags
            .iter()
            .filter(|d| d.message.contains("clock drift"))
            .collect();
        assert!(
            drift.is_empty(),
            "U > 1.0 should NOT trigger clock drift advisory: {:?}",
            drift
        );
    }

    // ── partitions ──────────────────────────────────────────────

    #[test]
    fn all_partitions_of_a_processor_share_its_time() {
        for (time_a, time_b, on_a, on_b, too_much) in [
            ("8 ms", "8 ms", "cpu.v1", "cpu.v2", Some("160.0% by the 2")),
            // One partition is a part of the processor, one is bound to it.
            ("8 ms", "8 ms", "cpu.v1", "v3", Some("160.0% by the 2")),
            // One thread in a partition, one beside it.
            ("8 ms", "3 ms", "cpu.v1", "cpu", Some("110.0% by the 2")),
            // All of the time, and less.
            ("9 ms", "1 ms", "cpu.v1", "cpu.v2", None),
            ("4 ms", "4 ms", "cpu.v1", "cpu.v2", None),
            // The next billionth is taken for a rounding error.
            ("10000000010 ps", "1 ms", "cpu.v1", "cpu2", None),
            (
                "10000000011 ps",
                "1 ms",
                "cpu.v1",
                "cpu2",
                Some("100.0% by the 1"),
            ),
            // No partition: the check of the processor itself reports it.
            ("8 ms", "8 ms", "cpu", "cpu", None),
        ] {
            let inst = crate::lib_tests::partitioned(time_a, time_b, on_a, on_b);
            let found: Vec<_> = SchedulingAnalysis
                .analyze(&inst)
                .into_iter()
                .filter(|d| d.message.contains("all its partitions"))
                .collect();
            let expected: Vec<_> = (too_much.into_iter())
                .map(|part| AnalysisDiagnostic {
                    severity: Severity::Error,
                    message: format!(
                        "processor 'cpu' is overloaded: utilization {part} threads of all its \
                         partitions (bound is 100%)"
                    ),
                    path: vec!["S.i".to_string(), "cpu".to_string()],
                    analysis: "scheduling".to_string(),
                    data: None,
                })
                .collect();
            assert_eq!(found, expected, "{time_a} on {on_a}, {time_b} on {on_b}");
        }
    }
}

/// Conformance tests: verify that the inlined scheduling math in
/// `compute_response_time` matches the Lean-proven decomposed functions
/// in `scheduling_verified`. Any divergence here means either the Lean
/// codegen or the actual implementation has drifted.
#[cfg(test)]
mod conformance_tests {
    use crate::scheduling_verified as verified;

    // ── Arithmetic conformance ───────────────────────────────────

    #[test]
    fn ceil_div_matches_inline() {
        // The actual code computes r.div_ceil(period) inline.
        // Verify the Lean-proven ceil_div produces the same result.
        let cases: &[(u64, u64)] = &[
            (0, 1),
            (1, 1),
            (1, 2),
            (7, 3),
            (6, 3),
            (9, 3),
            (10, 10),
            (11, 10),
            (100, 7),
            (1, 1000),
            (999, 1000),
            (1000, 1000),
            (1001, 1000),
            (u64::MAX / 2, 1000),
        ];
        for &(a, b) in cases {
            let inline = a.div_ceil(b);
            let proven = verified::ceil_div(a, b);
            assert_eq!(inline, proven, "ceil_div mismatch for ({a}, {b})");
        }
    }

    #[test]
    fn interference_matches_inline() {
        // Actual: activations = r.div_ceil(period); interference = activations * exec
        let cases: &[(u64, u64, u64)] = &[
            // (period, exec, r)
            (10, 2, 3),   // ceil(3/10)*2 = 2
            (10, 2, 10),  // ceil(10/10)*2 = 2
            (10, 2, 11),  // ceil(11/10)*2 = 4
            (5, 3, 12),   // ceil(12/5)*3 = 9
            (100, 50, 1), // ceil(1/100)*50 = 50
            (1, 1, 100),  // ceil(100/1)*1 = 100
        ];
        for &(period, hp_exec, r) in cases {
            let inline = r.div_ceil(period).saturating_mul(hp_exec);
            let proven = verified::interference(period, hp_exec, r);
            assert_eq!(
                inline, proven,
                "interference mismatch for period={period}, exec={hp_exec}, r={r}"
            );
        }
    }

    #[test]
    fn total_interference_matches_loop() {
        // Actual scheduling.rs accumulates interference in a for loop.
        // Verified version uses total_interference(&[(period, exec)], r).
        let hp_tasks: &[(u64, u64)] = &[(10, 2), (20, 3), (50, 5)];
        let test_r_values: &[u64] = &[1, 5, 10, 15, 20, 25, 30, 50, 100];

        for &r in test_r_values {
            // Compute inline (same as scheduling.rs loop body)
            let mut inline_total: u64 = 0;
            for &(period, hp_exec) in hp_tasks {
                let activations = r.div_ceil(period);
                inline_total = inline_total.saturating_add(activations.saturating_mul(hp_exec));
            }

            let proven = verified::total_interference(hp_tasks, r);
            assert_eq!(inline_total, proven, "total_interference mismatch at r={r}");
        }
    }

    #[test]
    fn rta_step_matches_inline() {
        let task_exec = 5u64;
        let hp_tasks: &[(u64, u64)] = &[(10, 2), (30, 4)];
        let test_r_values: &[u64] = &[5, 7, 10, 15, 20, 25];

        for &r in test_r_values {
            // Inline: new_r = exec + sum of ceil(r/Tj)*Cj
            let mut interference: u64 = 0;
            for &(period, hp_exec) in hp_tasks {
                let activations = r.div_ceil(period);
                interference = interference.saturating_add(activations.saturating_mul(hp_exec));
            }
            let inline_new_r = task_exec.saturating_add(interference);

            let proven = verified::rta_step(task_exec, hp_tasks, r);
            assert_eq!(inline_new_r, proven, "rta_step mismatch at r={r}");
        }
    }

    // ── Full RTA conformance ─────────────────────────────────────

    /// Run the actual (inlined) RTA iteration and return the same type as
    /// the verified version, so we can compare results directly.
    fn actual_rta(
        task_exec: u64,
        deadline: u64,
        higher_priority: &[(u64, u64)],
    ) -> verified::RtaResult {
        // This mirrors the actual scheduling.rs logic exactly, but uses
        // the verified RtaResult type for comparison.
        let mut r = task_exec;
        let max_iterations = deadline + 1; // use proven bound, not 100
        for _ in 0..=max_iterations {
            let mut interference: u64 = 0;
            for &(period, hp_exec) in higher_priority {
                let activations = r.div_ceil(period);
                interference = interference.saturating_add(activations.saturating_mul(hp_exec));
            }
            let new_r = task_exec.saturating_add(interference);
            if new_r == r {
                return verified::RtaResult::Converged(r);
            }
            if new_r > deadline {
                return verified::RtaResult::Diverged;
            }
            r = new_r;
        }
        verified::RtaResult::Diverged
    }

    #[test]
    fn rta_no_interference_converges_at_exec() {
        let actual = actual_rta(5, 20, &[]);
        let proven = verified::compute_response_time(5, 20, &[]);
        assert_eq!(actual, proven, "no-interference case");
        assert_eq!(proven, verified::RtaResult::Converged(5));
    }

    #[test]
    fn rta_single_hp_converges() {
        // Task: exec=3, deadline=10; HP: period=10, exec=2
        let actual = actual_rta(3, 10, &[(10, 2)]);
        let proven = verified::compute_response_time(3, 10, &[(10, 2)]);
        assert_eq!(actual, proven, "single-HP convergence");
        assert_eq!(proven, verified::RtaResult::Converged(5));
    }

    #[test]
    fn rta_overloaded_diverges() {
        // Task: exec=8, deadline=10; HP: period=10, exec=5
        let actual = actual_rta(8, 10, &[(10, 5)]);
        let proven = verified::compute_response_time(8, 10, &[(10, 5)]);
        assert_eq!(actual, proven, "overloaded divergence");
        assert_eq!(proven, verified::RtaResult::Diverged);
    }

    #[test]
    fn rta_multi_hp_converges() {
        // Task: exec=2, deadline=20; HP1: (5, 1), HP2: (10, 2)
        // R=2: 2 + ceil(2/5)*1 + ceil(2/10)*2 = 2+1+2 = 5
        // R=5: 2 + ceil(5/5)*1 + ceil(5/10)*2 = 2+1+2 = 5 (fixed point)
        let actual = actual_rta(2, 20, &[(5, 1), (10, 2)]);
        let proven = verified::compute_response_time(2, 20, &[(5, 1), (10, 2)]);
        assert_eq!(actual, proven, "multi-HP convergence");
        assert_eq!(proven, verified::RtaResult::Converged(5));
    }

    #[test]
    fn rta_conformance_systematic() {
        // Systematic test: sweep over a range of task parameters and
        // verify both implementations always agree.
        let exec_values = [1, 2, 3, 5, 8, 10];
        let deadline_values = [5, 10, 15, 20, 50];
        let hp_sets: &[&[(u64, u64)]] = &[
            &[],
            &[(10, 1)],
            &[(10, 2)],
            &[(5, 1), (10, 2)],
            &[(10, 3), (20, 4)],
            &[(5, 2), (10, 3), (20, 1)],
        ];

        for &task_exec in &exec_values {
            for &deadline in &deadline_values {
                if task_exec > deadline {
                    continue; // skip obviously infeasible
                }
                for &hp in hp_sets {
                    let actual = actual_rta(task_exec, deadline, hp);
                    let proven = verified::compute_response_time(task_exec, deadline, hp);
                    assert_eq!(
                        actual, proven,
                        "conformance mismatch: exec={task_exec}, deadline={deadline}, hp={hp:?}"
                    );
                }
            }
        }
    }
}
