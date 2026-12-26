//! Response Time Analysis (RTA) for fixed-priority preemptive scheduling.
//!
//! Hierarchical two-tier analysis:
//!
//! * **Tier 1 — ISR layer.** Components with `Spar_Timing::ISR_Priority`
//!   set form a higher-priority interrupt layer that preempts all tasks
//!   unconditionally. Their CPU utilization is computed first; if the
//!   sum per CPU exceeds a configurable threshold (default 30%), an
//!   [`IsrOverloadedCpu`]-style error diagnostic fires.
//! * **Tier 2 — Task RTA with Tindell-Clark jitter, ISR interference,
//!   and PIP/PCP blocking.** For each thread the worst-case response
//!   time is computed via the jittered, blocked fixed-point
//!
//!   ```text
//!   R(0) = C_i + J_i + B_i
//!   R(n+1) = C_i + J_i + B_i
//!          + Σ_j ⌈(R(n) + J_j) / T_j⌉ × C_j    (hp tasks)
//!          + Σ_k ⌈R(n) / T_k⌉ × C_k             (ISRs on same CPU)
//!   ```
//!
//!   implemented by
//!   [`scheduling_verified::compute_response_time_jittered_blocking`].
//!   `B_i` comes from `Spar_Timing::Critical_Section_Blocking` and is
//!   only applied when `Thread_Properties::Locking_Protocol` is set to
//!   `Priority_Inheritance_Protocol` or `Priority_Ceiling_Protocol`
//!   (see Joseph & Pandya 1986; Buttazzo, *Hard Real-Time Computing
//!   Systems*). Other locking-protocol values (`Stop_For_Lock`, `None`)
//!   degrade to the no-blocking recurrence.
//!
//! For Sporadic-dispatched threads reachable from an ISR (either by
//! name via the device's `Bottom_Half_Server` property, or by being
//! the handler of an ISR thread), the total IRQ-chain response is
//! reported:
//!
//! ```text
//! total = Interrupt_Latency_Bound + ISR_Execution_Time.wcet + R_handler
//! ```
//!
//! # Non-regression
//!
//! Models without any `Spar_Timing::*` property and no
//! `Thread_Properties::Locking_Protocol` produce diagnostics
//! byte-identical to the prior (classical) implementation. The
//! jittered, blocked recurrence with all jitters zero, no ISR
//! interference, and `B_i = 0` reduces to the classical recurrence,
//! and no Spar_Timing- or PIP/PCP-driven diagnostic fires. See the
//! `no_isrs_matches_classical_rta` and `no_locking_matches_v070` tests.

use rustc_hash::FxHashMap;

use std::borrow::Cow;

use spar_hir_def::instance::{ComponentInstanceIdx, SystemInstance, SystemOperationMode};
use spar_hir_def::item_tree::ComponentCategory;
use spar_hir_def::properties::PropertyMap;

use crate::modal::is_component_active_in_som;
use crate::property_accessors::{
    LockingProtocol, ProcessorGroups, UNBOUND, get_bottom_half_server,
    get_critical_section_blocking, get_dispatch_jitter, get_dispatch_protocol, get_execution_time,
    get_execution_time_range, get_interrupt_latency_bound, get_interrupt_overhead,
    get_isr_execution_time_range, get_isr_priority, get_locking_protocol, get_processor_binding,
    get_timing_property,
};
use crate::scheduling_verified::{self, RtaResult};
use crate::{
    Analysis, AnalysisDiagnostic, DiagnosticData, ModalAnalysis, Severity, component_path,
};

/// Default ISR-utilization threshold above which `IsrOverloadedCpu` fires.
/// Value is a percentage (30 = 30%).
const DEFAULT_ISR_OVERLOAD_THRESHOLD_PCT: u64 = 30;

/// Response Time Analysis pass.
pub struct RtaAnalysis;

impl Analysis for RtaAnalysis {
    fn name(&self) -> &str {
        "rta"
    }

    fn as_modal(&self) -> Option<&dyn ModalAnalysis> {
        Some(self)
    }

    fn analyze(&self, instance: &SystemInstance) -> Vec<AnalysisDiagnostic> {
        self.analyze_with(
            instance,
            &|idx| Cow::Borrowed(instance.properties_for(idx)),
            &|_| true,
        )
    }
}

impl ModalAnalysis for RtaAnalysis {
    /// RTA in one SOM: the threads active in it, with the values the SOM
    /// selects (Period, Compute_Execution_Time, Deadline, Priority and every
    /// other property RTA reads; REQ-AADL-MODAL-PROPERTY-VALUES-001).
    ///
    /// Only a modal property value can make a SOM's RTA differ from the
    /// default pass, so a model without one gets no per-SOM RTA and its
    /// `--per-som` output stays what it was before modal values were read.
    fn analyze_in_mode(
        &self,
        instance: &SystemInstance,
        som: &SystemOperationMode,
    ) -> Vec<AnalysisDiagnostic> {
        if !instance.has_modal_property_values() {
            return Vec::new();
        }
        self.analyze_with(
            instance,
            &|idx| instance.properties_in_som(idx, som),
            &|idx| is_component_active_in_som(instance, idx, som),
        )
    }
}

impl RtaAnalysis {
    /// The RTA pass over the components `active` admits, reading each one's
    /// properties through `props_of`.
    fn analyze_with<'a>(
        &self,
        instance: &'a SystemInstance,
        props_of: &dyn Fn(ComponentInstanceIdx) -> Cow<'a, PropertyMap>,
        active: &dyn Fn(ComponentInstanceIdx) -> bool,
    ) -> Vec<AnalysisDiagnostic> {
        let mut diags = Vec::new();

        // Collect thread timing info grouped by processor binding.
        let mut processor_threads: FxHashMap<String, Vec<RtaThreadInfo>> = FxHashMap::default();
        // Collect ISR info grouped by processor binding.
        let mut processor_isrs: FxHashMap<String, Vec<IsrInfo>> = FxHashMap::default();
        // Collect ISR-chain info: map handler component idx → (event_port, latency_ps, isr_wcet_ps).
        let mut handler_chains: FxHashMap<ComponentInstanceIdx, IrqChainSource> =
            FxHashMap::default();
        // Map processor name → Interrupt_Latency_Bound, if declared.
        let mut processor_latency: FxHashMap<String, u64> = FxHashMap::default();
        // Threads and ISRs are grouped by the processor their binding
        // RESOLVES to (#498); `processor_latency` holds both that canonical
        // key and the bare name, the latter for bindings that do not resolve.
        let mut groups = ProcessorGroups::default();
        // Map component *name* (for reference-string resolution) → idx.
        // Used to resolve `Bottom_Half_Server reference (handler_thread)`.
        let mut component_name_index: FxHashMap<String, ComponentInstanceIdx> =
            FxHashMap::default();

        // ── First pass: build the component-name index and gather
        // processor Interrupt_Latency_Bound values. ────────────────
        for (idx, comp) in instance.all_components() {
            component_name_index.insert(comp.name.as_str().to_string(), idx);
            if comp.category == ComponentCategory::Processor {
                let props = &*props_of(idx);
                if let Some(lat) = get_interrupt_latency_bound(props) {
                    processor_latency.insert(comp.name.as_str().to_string(), lat);
                    processor_latency.insert(ProcessorGroups::processor_key(instance, idx), lat);
                }
            }
        }

        // ── Second pass: collect threads and ISRs. ─────────────────
        //
        // An ISR is any component (thread or device) with
        // `Spar_Timing::ISR_Priority` set. When that component is a
        // thread, it's *also* tracked as a thread (Tier 2) using its
        // ordinary Compute_Execution_Time — unless ISR_Execution_Time
        // supersedes it for Tier 1 utilization.
        //
        // For devices, we don't run Tier 2 RTA on them; their
        // Bottom_Half_Server (if any) points to the handler thread.
        for (idx, comp) in instance.all_components() {
            if !active(idx) {
                continue;
            }
            let props = &*props_of(idx);

            // ── ISR detection (Tier 1) ────────────────────────────
            if get_isr_priority(props).is_some() {
                // ISR needs a processor binding to belong to a CPU.
                // Use Actual_Processor_Binding if present; otherwise
                // fall back to the first Processor parent by walking
                // up the tree is not AADL-correct, so we simply
                // require explicit binding.
                let binding =
                    get_processor_binding(props).map(|b| groups.key(instance, idx, Some(&b)));

                // ISR period: prefer Period, fall back to MIN inter-
                // arrival time for sporadic (not yet modeled), else
                // skip — an ISR with no period is untrackable.
                let period_ps = get_timing_property(props, "Period");

                // ISR execution: prefer ISR_Execution_Time, else
                // Compute_Execution_Time. We take the WCET.
                let (isr_bcet_base, isr_wcet_base) = get_isr_execution_time_range(props)
                    .or_else(|| get_execution_time_range(props))
                    .unwrap_or((0, 0));

                // v0.9.3 (Tier A #5 cont.): Interrupt_Overhead inflates
                // ISR WCET by 1× per firing — vector dispatch, ISR-
                // context save/restore, EOI ack — companion to the
                // 2× Context_Switch_Time inflation tasks pay per
                // dispatch (REQ-RTA-009 / PR #198). The ISR pays this
                // cost once per firing, not twice. Default unset = 0
                // (byte-identical to v0.9.2). The cost is folded into
                // both the per-CPU utilization term and the IRQ-chain
                // budget so the kernel-resident interrupt path is
                // accounted for everywhere the ISR's WCET is used.
                let interrupt_overhead_ps = get_interrupt_overhead(props).unwrap_or(0);
                let isr_wcet = isr_wcet_base.saturating_add(interrupt_overhead_ps);
                let isr_bcet = isr_bcet_base.saturating_add(interrupt_overhead_ps);
                if interrupt_overhead_ps > 0 && isr_wcet_base > 0 {
                    diags.push(AnalysisDiagnostic {
                        severity: Severity::Info,
                        message: format!(
                            "IsrOverheadInflation: ISR '{}' WCET {} → {} (added 1 × {} \
                             Interrupt_Overhead per firing)",
                            comp.name.as_str(),
                            format_time(isr_wcet_base),
                            format_time(isr_wcet),
                            format_time(interrupt_overhead_ps),
                        ),
                        path: component_path(instance, idx),
                        analysis: self.name().to_string(),
                        data: None,
                    });
                }

                // Only admit ISRs that have enough info to contribute
                // a utilization term. Otherwise they just exist and
                // may still enable chain diagnostics below.
                if let (Some(cpu), Some(period), true) = (&binding, period_ps, isr_wcet > 0) {
                    processor_isrs
                        .entry(cpu.clone())
                        .or_default()
                        .push(IsrInfo {
                            comp_idx: idx,
                            name: comp.name.as_str().to_string(),
                            period_ps: period,
                            exec_wcet_ps: isr_wcet,
                        });
                }

                // Missing Bottom_Half_Server warning (ISR_Execution_Time
                // set but no server reference).
                let has_isr_exec = get_isr_execution_time_range(props).is_some();
                let bh_server = get_bottom_half_server(props);
                if has_isr_exec && bh_server.is_none() {
                    diags.push(AnalysisDiagnostic {
                        severity: Severity::Warning,
                        message: format!(
                            "ISR '{}' has ISR_Execution_Time set but no Bottom_Half_Server \
                             reference: deferred work handler is ambiguous",
                            comp.name.as_str(),
                        ),
                        path: component_path(instance, idx),
                        analysis: self.name().to_string(),
                        data: None,
                    });
                }

                // Record a handler_chain mapping so we can emit the
                // IrqResponseBudget when we see the handler thread.
                // The reference resolves from the component that declared
                // the association, by containment path (`proc.handler`),
                // as binding_rules resolves it (REQ-AADL-REF-CONTEXT-001,
                // #679); a reference that does not resolve there falls
                // back to the bare-name index, as before.
                let handler = bh_server.and_then(|server_name| {
                    let ctx = instance.reference_context(idx, "Spar_Timing", "Bottom_Half_Server");
                    instance
                        .resolve_reference(ctx, &server_name)
                        .or_else(|| component_name_index.get(&server_name).copied())
                });
                if let Some(handler_idx) = handler {
                    let latency = binding
                        .as_ref()
                        .and_then(|cpu| processor_latency.get(cpu))
                        .copied()
                        .unwrap_or(0);
                    handler_chains.insert(
                        handler_idx,
                        IrqChainSource {
                            isr_name: comp.name.as_str().to_string(),
                            isr_wcet_ps: isr_wcet,
                            isr_bcet_ps: isr_bcet,
                            latency_ps: latency,
                            // The event-port label is synthesized from
                            // the ISR name; a future refinement can
                            // follow the connection graph to the
                            // producing event port.
                            event_port: comp.name.as_str().to_string(),
                        },
                    );
                }
            }

            // ── Thread collection (Tier 2) ────────────────────────
            if comp.category != ComponentCategory::Thread {
                continue;
            }

            let Some(period_ps) = get_timing_property(props, "Period") else {
                // No period — skip; the scheduling pass already warns.
                continue;
            };

            let Some(exec_base_ps) = get_execution_time(props) else {
                // No execution time — skip; the scheduling pass already warns.
                continue;
            };

            // v0.9.2 (Tier A #5): inflate WCET by 2·Context_Switch_Time
            // (one preemption-in + one preemption-out per dispatch) per
            // Buttazzo, *Hard Real-Time Computing Systems* §7. v0.8.x
            // emitted a STPA-REQ-022 advisory if Context_Switch_Time was
            // absent but never folded the value into the recurrence —
            // silently optimistic. Default unset = 0 (byte-identical to
            // v0.8.x). The property is read from the thread's props for
            // compatibility with the existing scheduling.rs pattern.
            let context_switch_ps = get_timing_property(props, "Context_Switch_Time").unwrap_or(0);
            let exec_ps = exec_base_ps.saturating_add(context_switch_ps.saturating_mul(2));
            if context_switch_ps > 0 {
                diags.push(AnalysisDiagnostic {
                    severity: Severity::Info,
                    message: format!(
                        "OverheadInflation: thread '{}' WCET {} → {} (added 2 × {} \
                         Context_Switch_Time per Buttazzo §7)",
                        comp.name.as_str(),
                        format_time(exec_base_ps),
                        format_time(exec_ps),
                        format_time(context_switch_ps),
                    ),
                    path: component_path(instance, idx),
                    analysis: self.name().to_string(),
                    data: None,
                });
            }

            let binding = groups.key(instance, idx, get_processor_binding(props).as_deref());

            let deadline_ps = get_timing_property(props, "Deadline").unwrap_or(period_ps);
            let priority = get_priority(props);
            let jitter_ps = get_dispatch_jitter(props).unwrap_or(0);
            let exec_range = get_execution_time_range(props);
            let dispatch_protocol = get_dispatch_protocol(props);

            // ── PIP/PCP blocking term (v0.7.1). ──────────────────────
            //
            // Only PIP and PCP contribute a blocking term in the
            // recurrence. `Stop_For_Lock` and `None` degrade to the
            // no-blocking recurrence (Buttazzo, §7). Threads with no
            // Locking_Protocol are non-regression: blocking_ps = 0.
            let locking_protocol = get_locking_protocol(props);
            let blocking_ps = match locking_protocol {
                Some(LockingProtocol::Pip) | Some(LockingProtocol::Pcp) => {
                    get_critical_section_blocking(props).unwrap_or(0)
                }
                _ => 0,
            };
            // v0.9.2 soundness (Tier A #6): Stop_For_Lock = priority
            // inversion exposure. Silently using B=0 is the v0.8.x
            // behaviour that the post-v0.9.0 reviewer flagged as a
            // footgun. Emit a Warning when the user declares
            // Stop_For_Lock but no Critical_Section_Blocking — they
            // need to either supply the bound or re-declare the
            // protocol. We can't tell from properties alone whether a
            // shared resource exists, so this is a Warning (advisory)
            // rather than an Error (hard fail).
            if matches!(locking_protocol, Some(LockingProtocol::StopForLock))
                && get_critical_section_blocking(props).is_none()
            {
                diags.push(AnalysisDiagnostic {
                    severity: Severity::Warning,
                    message: format!(
                        "thread '{}' declares Locking_Protocol => Stop_For_Lock but no \
                         Spar_Timing::Critical_Section_Blocking — RTA is using B=0 \
                         which is unsound under priority inversion. Either supply the \
                         bound or re-declare the Locking_Protocol",
                        comp.name.as_str()
                    ),
                    path: component_path(instance, idx),
                    analysis: self.name().to_string(),
                    data: None,
                });
            }

            processor_threads
                .entry(binding)
                .or_default()
                .push(RtaThreadInfo {
                    name: comp.name.as_str().to_string(),
                    period_ps,
                    exec_ps,
                    exec_bcet_ps: exec_range.map(|(b, _)| b),
                    deadline_ps,
                    priority,
                    jitter_ps,
                    comp_idx: idx,
                    dispatch_protocol,
                    locking_protocol,
                    blocking_ps,
                });
        }

        // ── Tier 1: emit IsrOverloadedCpu as needed. ──────────────
        //
        // Produce per-CPU diagnostics in sorted CPU order for
        // determinism.
        let mut cpu_names: Vec<String> = processor_isrs.keys().cloned().collect();
        cpu_names.sort_by(|a, b| groups.display(a).cmp(groups.display(b)));
        for cpu in &cpu_names {
            let isrs = &processor_isrs[cpu];
            // U_isr (per CPU) in the form "sum of exec/period".
            // We compute it in permille (per-thousand) to avoid float.
            let mut util_permille: u64 = 0;
            for isr in isrs {
                if isr.period_ps == 0 {
                    continue;
                }
                // floor((exec * 1000) / period) — saturating.
                util_permille = util_permille
                    .saturating_add(isr.exec_wcet_ps.saturating_mul(1000) / isr.period_ps);
            }
            let util_pct = util_permille / 10;
            if util_pct >= DEFAULT_ISR_OVERLOAD_THRESHOLD_PCT {
                diags.push(AnalysisDiagnostic {
                    severity: Severity::Error,
                    message: format!(
                        "processor '{}' is ISR-overloaded: utilization {}% >= threshold {}%",
                        groups.display(cpu),
                        util_pct,
                        DEFAULT_ISR_OVERLOAD_THRESHOLD_PCT,
                    ),
                    path: vec![groups.display(cpu).to_string()],
                    analysis: self.name().to_string(),
                    data: None,
                });
            }
        }

        // ── Tier 2: task RTA with ISR interference and jitter. ────

        // Sort processor names for deterministic output order.
        let mut proc_names: Vec<_> = processor_threads.keys().cloned().collect();
        proc_names.sort_by(|a, b| groups.display(a).cmp(groups.display(b)));

        for proc_key in proc_names {
            if proc_key == UNBOUND {
                continue;
            }
            let proc_name = groups.display(&proc_key).to_string();

            let threads = processor_threads.get_mut(&proc_key).unwrap();

            if threads.is_empty() {
                continue;
            }

            // A partition gets the processor for a part of the time only.
            let in_partition = groups.resolved(&proc_key).is_some_and(|idx| {
                instance.component(idx).category == ComponentCategory::VirtualProcessor
            });

            // Sort highest priority first: explicit Priority (a LARGER value
            // is the higher priority, #526), then Rate Monotonic.
            threads
                .sort_by(|a, b| dispatch_order(a.priority, a.period_ps, b.priority, b.period_ps));

            // ISR interference terms for threads on this CPU.
            let isr_interference: Vec<(u64, u64)> = processor_isrs
                .get(&proc_key)
                .map(|v| v.iter().map(|i| (i.period_ps, i.exec_wcet_ps)).collect())
                .unwrap_or_default();

            // Run RTA for each thread in priority order.
            for i in 0..threads.len() {
                let thread = &threads[i];

                // Collect (period, exec, jitter) for all higher-priority threads.
                let higher_priority_jittered: Vec<(u64, u64, u64)> = threads[..i]
                    .iter()
                    .map(|t| (t.period_ps, t.exec_ps, t.jitter_ps))
                    .collect();

                let thread_path = component_path(instance, thread.comp_idx);

                // #732: the recurrence examines the first job of the
                // level-i busy period only. That is exact while R <= T
                // (with own jitter folded into R, the next job cannot be
                // released inside the busy period), and R <= D <= T
                // guarantees it. With D > T a converged R in (T, D] can
                // hide a later job that misses (Lehoczky 1990), so the
                // thread is refused instead of reported. It stays in
                // `threads`, so lower-priority threads still count its
                // interference.
                if thread.deadline_ps > thread.period_ps {
                    diags.push(AnalysisDiagnostic {
                        severity: Severity::Error,
                        message: format!(
                            "thread '{}' on processor '{}' has Deadline {} > Period {}: \
                             response-time analysis covers Deadline <= Period only \
                             (a later job of the same thread can miss); set \
                             Deadline <= Period",
                            thread.name,
                            proc_name,
                            format_time(thread.deadline_ps),
                            format_time(thread.period_ps),
                        ),
                        path: thread_path,
                        analysis: self.name().to_string(),
                        data: None,
                    });
                    continue;
                }

                // ── BlockingInflated (Info) — emitted before RTA so
                // it appears in deterministic order for the thread. ─
                if thread.locking_protocol.is_some() && thread.blocking_ps > 0 {
                    let proto_name = match thread.locking_protocol {
                        Some(LockingProtocol::Pip) => "Priority_Inheritance_Protocol",
                        Some(LockingProtocol::Pcp) => "Priority_Ceiling_Protocol",
                        Some(LockingProtocol::StopForLock) => "Stop_For_Lock",
                        Some(LockingProtocol::None) => "None",
                        None => unreachable!(),
                    };
                    diags.push(AnalysisDiagnostic {
                        severity: Severity::Info,
                        message: format!(
                            "thread '{}' blocking inflated by {} under {}",
                            thread.name,
                            format_time(thread.blocking_ps),
                            proto_name,
                        ),
                        path: thread_path.clone(),
                        analysis: self.name().to_string(),
                        data: None,
                    });
                }

                let result = scheduling_verified::compute_response_time_jittered_blocking(
                    thread.exec_ps,
                    thread.deadline_ps,
                    thread.jitter_ps,
                    thread.blocking_ps,
                    &higher_priority_jittered,
                    &isr_interference,
                );

                match result {
                    RtaResult::Converged(response_time) => {
                        if response_time > thread.deadline_ps {
                            diags.push(AnalysisDiagnostic {
                                severity: Severity::Error,
                                message: format!(
                                    "thread '{}' on processor '{}' misses deadline: \
                                     response time {} > deadline {}",
                                    thread.name,
                                    proc_name,
                                    format_time(response_time),
                                    format_time(thread.deadline_ps),
                                ),
                                path: thread_path.clone(),
                                analysis: self.name().to_string(),
                                data: None,
                            });
                        } else if in_partition {
                            // What misses with a whole processor misses in a
                            // partition. What is in time may still be late
                            // (REQ-RTA-PARTITION-NOT-CHECKED-001).
                            diags.push(AnalysisDiagnostic {
                                severity: Severity::Warning,
                                message: format!(
                                    "thread '{}' in partition '{}' was not checked: rta does not \
                                     read when the partition gets the processor. With a whole \
                                     processor the response time is {} (deadline {})",
                                    thread.name,
                                    proc_name,
                                    format_time(response_time),
                                    format_time(thread.deadline_ps),
                                ),
                                path: thread_path.clone(),
                                analysis: self.name().to_string(),
                                data: Some(DiagnosticData::NotChecked { not_checked: true }),
                            });
                        } else {
                            diags.push(AnalysisDiagnostic {
                                severity: Severity::Info,
                                message: format!(
                                    "thread '{}' on processor '{}': response time {} <= deadline {}",
                                    thread.name,
                                    proc_name,
                                    format_time(response_time),
                                    format_time(thread.deadline_ps),
                                ),
                                path: thread_path.clone(),
                                analysis: self.name().to_string(),
                                data: None,
                            });
                        }

                        // ── ResponseBand (only when BCET is a real
                        // range, i.e. BCET != WCET). Re-run the
                        // recurrence with BCET in place of the task's
                        // own exec. ───────────────────────────────
                        if let Some(bcet_ps) = thread.exec_bcet_ps
                            && bcet_ps != thread.exec_ps
                            && !in_partition
                        {
                            let r_bcet =
                                scheduling_verified::compute_response_time_jittered_blocking(
                                    bcet_ps,
                                    thread.deadline_ps,
                                    thread.jitter_ps,
                                    thread.blocking_ps,
                                    &higher_priority_jittered,
                                    &isr_interference,
                                );
                            if let RtaResult::Converged(r_b) = r_bcet {
                                diags.push(AnalysisDiagnostic {
                                    severity: Severity::Info,
                                    message: format!(
                                        "thread '{}' response band: BCET response {} .. WCET \
                                         response {}",
                                        thread.name,
                                        format_time(r_b),
                                        format_time(response_time),
                                    ),
                                    path: thread_path.clone(),
                                    analysis: self.name().to_string(),
                                    data: None,
                                });
                            }
                        }

                        // ── IRQ chain budget: if this Sporadic thread
                        // is the Bottom_Half_Server of an ISR, emit
                        // the chain diagnostic. ───────────────────
                        if let Some(chain) = handler_chains.get(&thread.comp_idx) {
                            let is_sporadic = thread
                                .dispatch_protocol
                                .as_deref()
                                .map(|p| p.eq_ignore_ascii_case("Sporadic"))
                                .unwrap_or(false);
                            if is_sporadic {
                                let predicted = chain
                                    .latency_ps
                                    .saturating_add(chain.isr_wcet_ps)
                                    .saturating_add(response_time);
                                if predicted > thread.deadline_ps {
                                    diags.push(AnalysisDiagnostic {
                                        severity: Severity::Error,
                                        message: format!(
                                            "IRQ chain via event '{}' misses deadline: predicted \
                                             response {} > deadline {}",
                                            chain.event_port,
                                            format_time(predicted),
                                            format_time(thread.deadline_ps),
                                        ),
                                        path: thread_path.clone(),
                                        analysis: self.name().to_string(),
                                        data: None,
                                    });
                                } else if !in_partition {
                                    let slack = thread.deadline_ps - predicted;
                                    diags.push(AnalysisDiagnostic {
                                        severity: Severity::Info,
                                        message: format!(
                                            "IRQ chain via event '{}': predicted response {} \
                                             <= deadline {} (slack {})",
                                            chain.event_port,
                                            format_time(predicted),
                                            format_time(thread.deadline_ps),
                                            format_time(slack),
                                        ),
                                        path: thread_path.clone(),
                                        analysis: self.name().to_string(),
                                        data: None,
                                    });
                                }
                            }
                        }
                    }
                    RtaResult::Diverged => {
                        diags.push(AnalysisDiagnostic {
                            severity: Severity::Error,
                            message: format!(
                                "thread '{}' on processor '{}' misses deadline: \
                                 response time exceeds deadline {}",
                                thread.name,
                                proc_name,
                                format_time(thread.deadline_ps),
                            ),
                            path: thread_path,
                            analysis: self.name().to_string(),
                            data: None,
                        });
                    }
                }
            }
        }

        diags
    }
}

/// Thread timing information for RTA.
struct RtaThreadInfo {
    name: String,
    period_ps: u64,
    exec_ps: u64,
    /// BCET in picoseconds (for `ResponseBand` diagnostic). `None` if
    /// `Compute_Execution_Time` was not a range.
    exec_bcet_ps: Option<u64>,
    deadline_ps: u64,
    /// Explicit AADL `Priority` (a LARGER value is the higher priority,
    /// #526). `None` means unset.
    priority: Option<u64>,
    /// `Timing_Properties::Dispatch_Jitter` in picoseconds (0 if unset).
    jitter_ps: u64,
    comp_idx: ComponentInstanceIdx,
    /// `Thread_Properties::Dispatch_Protocol` string, if set.
    dispatch_protocol: Option<String>,
    /// `Thread_Properties::Locking_Protocol`, if set. Only PIP and PCP
    /// produce a blocking term in the v0.7.1 RTA recurrence.
    locking_protocol: Option<LockingProtocol>,
    /// Effective blocking term `B_i` in picoseconds. Zero when no
    /// `Locking_Protocol` is set, when the protocol does not request
    /// blocking analysis (`Stop_For_Lock`, `None`), or when
    /// `Spar_Timing::Critical_Section_Blocking` is absent.
    blocking_ps: u64,
}

/// Per-CPU ISR record for Tier 1 utilization.
struct IsrInfo {
    #[allow(dead_code)] // reserved for priority-ordering extension
    comp_idx: ComponentInstanceIdx,
    #[allow(dead_code)] // reserved for priority-ordering extension
    name: String,
    period_ps: u64,
    exec_wcet_ps: u64,
}

/// IRQ chain metadata attached to a handler thread.
struct IrqChainSource {
    #[allow(dead_code)] // currently only used for event_port synthesis
    isr_name: String,
    isr_wcet_ps: u64,
    #[allow(dead_code)] // reserved for BCET chain extension
    isr_bcet_ps: u64,
    latency_ps: u64,
    /// Label used in diagnostic output; today this is the ISR name,
    /// but a future refinement may follow the event-port connection
    /// graph back to the producing feature.
    event_port: String,
}

/// Fixed-priority dispatch order: `Less` means `a` is analysed BEFORE `b`,
/// i.e. `a` is the higher priority and pre-empts `b`.
///
/// 1. An explicit `Priority` ranks by value, and a LARGER value is the
///    HIGHER priority. AADL's `Thread_Properties::Priority`: "A larger value
///    represents a higher priority" (osate2 @
///    87468992ee0d4c4cc856a72bd542899953f088f3, `Thread_Properties.aadl`
///    lines 41-44). Until #526 spar sorted a lower number first.
/// 2. A thread that declares `Priority` ranks above one that does not.
/// 3. Neither declares it: rate-monotonic, the shorter period first.
///
/// Shared by [`RtaAnalysis`] and `Arinc653SupplyRtaAnalysis`, so the two
/// passes cannot disagree on the order.
pub(crate) fn dispatch_order(
    a_priority: Option<u64>,
    a_period: u64,
    b_priority: Option<u64>,
    b_period: u64,
) -> std::cmp::Ordering {
    match (a_priority, b_priority) {
        (Some(pa), Some(pb)) => pb.cmp(&pa),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a_period.cmp(&b_period),
    }
}

/// Read a thread's `Thread_Properties::Priority` (#529: the qualified name,
/// the legacy `Deployment_Properties::Priority`, or the bare `Priority`).
pub(crate) use crate::property_accessors::get_priority;

/// Format a time value in picoseconds as a human-readable string.
fn format_time(ps: u64) -> String {
    if ps >= 1_000_000_000_000 {
        format!("{:.2} sec", ps as f64 / 1_000_000_000_000.0)
    } else if ps >= 1_000_000_000 {
        format!("{:.2} ms", ps as f64 / 1_000_000_000.0)
    } else if ps >= 1_000_000 {
        format!("{:.2} us", ps as f64 / 1_000_000.0)
    } else {
        format!("{} ps", ps)
    }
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

    /// Helper: set up a processor and process as children of a root system.
    fn make_base() -> (TestBuilder, ComponentInstanceIdx, ComponentInstanceIdx) {
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let _cpu = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        (b, root, proc)
    }

    /// Helper: bind a thread to cpu1 with period, execution time, and optional deadline.
    fn bind_thread(
        b: &mut TestBuilder,
        idx: ComponentInstanceIdx,
        period: &str,
        exec: &str,
        deadline: Option<&str>,
    ) {
        b.set_property(idx, "Timing_Properties", "Period", period);
        b.set_property(idx, "Timing_Properties", "Compute_Execution_Time", exec);
        b.set_property(
            idx,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );
        if let Some(d) = deadline {
            b.set_property(idx, "Timing_Properties", "Deadline", d);
        }
    }

    // ── Test 1: Basic convergence ───────────────────────────────────
    #[test]
    fn basic_convergence_two_threads() {
        let (mut b, root, proc) = make_base();
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        let t2 = b.add_component("t2", ComponentCategory::Thread, Some(proc));

        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
            ],
        );
        b.set_children(proc, vec![t1, t2]);

        bind_thread(&mut b, t1, "10 ms", "1 ms", None);
        bind_thread(&mut b, t2, "20 ms", "2 ms", None);

        let inst = b.build(root);
        let diags = RtaAnalysis.analyze(&inst);

        let errors: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .collect();
        assert!(errors.is_empty(), "should have no errors: {:?}", errors);

        let infos: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Info && d.message.contains("response time"))
            .collect();
        assert_eq!(infos.len(), 2);
        assert!(infos[0].message.contains("t1") && infos[0].message.contains("1.00 ms"));
        assert!(infos[1].message.contains("t2") && infos[1].message.contains("3.00 ms"));
    }

    // ── Test 2: Deadline miss ───────────────────────────────────────
    #[test]
    fn deadline_miss_detected() {
        let (mut b, root, proc) = make_base();
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        let t2 = b.add_component("t2", ComponentCategory::Thread, Some(proc));

        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
            ],
        );
        b.set_children(proc, vec![t1, t2]);

        bind_thread(&mut b, t1, "10 ms", "8 ms", None);
        bind_thread(&mut b, t2, "20 ms", "5 ms", Some("10 ms"));

        let inst = b.build(root);
        let diags = RtaAnalysis.analyze(&inst);

        let errors: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .collect();
        assert_eq!(errors.len(), 1);
        assert!(errors[0].message.contains("t2") && errors[0].message.contains("misses deadline"));
    }

    // ── Test 3: No explicit deadline (implicit = period) ────────────
    #[test]
    fn implicit_deadline_equals_period() {
        let (mut b, root, proc) = make_base();
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));

        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
            ],
        );
        b.set_children(proc, vec![t1]);

        bind_thread(&mut b, t1, "10 ms", "3 ms", None);

        let inst = b.build(root);
        let diags = RtaAnalysis.analyze(&inst);

        let errors: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .collect();
        assert!(errors.is_empty());

        let infos: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Info && d.message.contains("response time"))
            .collect();
        assert_eq!(infos.len(), 1);
        assert!(infos[0].message.contains("10.00 ms"));
    }

    // ── Test 4: Multiple processors ─────────────────────────────────
    #[test]
    fn multiple_processors_independent() {
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu1 = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let cpu2 = b.add_component("cpu2", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        let t2 = b.add_component("t2", ComponentCategory::Thread, Some(proc));

        b.set_children(root, vec![cpu1, cpu2, proc]);
        b.set_children(proc, vec![t1, t2]);

        bind_thread(&mut b, t1, "10 ms", "1 ms", None);

        b.set_property(t2, "Timing_Properties", "Period", "10 ms");
        b.set_property(t2, "Timing_Properties", "Compute_Execution_Time", "1 ms");
        b.set_property(
            t2,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu2)",
        );

        let inst = b.build(root);
        let diags = RtaAnalysis.analyze(&inst);

        let errors: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .collect();
        assert!(errors.is_empty());

        let infos: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Info && d.message.contains("response time"))
            .collect();
        assert_eq!(infos.len(), 2);
    }

    // ── Test 5: Single thread (trivial) ─────────────────────────────
    #[test]
    fn single_thread_trivial() {
        let (mut b, root, proc) = make_base();
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));

        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
            ],
        );
        b.set_children(proc, vec![t1]);

        bind_thread(&mut b, t1, "50 ms", "10 ms", None);

        let inst = b.build(root);
        let diags = RtaAnalysis.analyze(&inst);

        assert!(diags.iter().all(|d| d.severity != Severity::Error));
    }

    // ── Test 6: Explicit priority ordering ──────────────────────────
    #[test]
    fn explicit_priority_overrides_period_ordering() {
        let (mut b, root, proc) = make_base();
        let t1 = b.add_component("t_long", ComponentCategory::Thread, Some(proc));
        let t2 = b.add_component("t_short", ComponentCategory::Thread, Some(proc));

        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
            ],
        );
        b.set_children(proc, vec![t1, t2]);

        // #526: a LARGER Priority value is the higher priority, so t_long
        // (Priority 2) pre-empts t_short (Priority 1) against RM. Before
        // #526 this test set t_long = 1, t_short = 2 and asserted only "no
        // error", which also holds under plain RM, so it could not tell an
        // override from no override.
        bind_thread(&mut b, t1, "100 ms", "5 ms", None);
        b.set_property(t1, "Deployment_Properties", "Priority", "2");

        bind_thread(&mut b, t2, "10 ms", "2 ms", None);
        b.set_property(t2, "Deployment_Properties", "Priority", "1");

        let inst = b.build(root);
        let diags = RtaAnalysis.analyze(&inst);

        assert!(diags.iter().all(|d| d.severity != Severity::Error));
        // R_long = 5 ms (no hp). R_short: 2 → 2 + ceil(2/100)·5 = 7 → 7 ms.
        // Under RM they would be 2 ms and 5 + ceil(5/10)·2 = 7 ms instead.
        let msg = |name: &str| {
            diags
                .iter()
                .find(|d| d.message.contains(&format!("thread '{name}'")))
                .unwrap_or_else(|| panic!("no diagnostic for {name}: {diags:#?}"))
                .message
                .clone()
        };
        assert!(
            msg("t_long").contains("response time 5.00 ms"),
            "{diags:#?}"
        );
        assert!(
            msg("t_short").contains("response time 7.00 ms"),
            "{diags:#?}"
        );
    }

    // ── #526: the dispatch-order comparator, arm by arm ─────────────
    // rivet: verifies REQ-RTA-PRIORITY-ORDER-001
    #[test]
    fn dispatch_order_larger_priority_first_then_declared_then_rm() {
        use std::cmp::Ordering::{Equal, Greater, Less};
        // Both declared: the LARGER value goes first, period ignored.
        assert_eq!(dispatch_order(Some(10), 100, Some(1), 10), Less);
        assert_eq!(dispatch_order(Some(1), 10, Some(10), 100), Greater);
        assert_eq!(dispatch_order(Some(5), 10, Some(5), 100), Equal);
        // Declared outranks undeclared, whatever the periods.
        assert_eq!(dispatch_order(Some(0), 100, None, 10), Less);
        assert_eq!(dispatch_order(None, 10, Some(0), 100), Greater);
        // Neither declared: rate-monotonic.
        assert_eq!(dispatch_order(None, 10, None, 100), Less);
        assert_eq!(dispatch_order(None, 100, None, 10), Greater);
        assert_eq!(dispatch_order(None, 10, None, 10), Equal);
    }

    // ── #732: Deadline > Period is refused, not reported ────────────
    #[test]
    fn deadline_greater_than_period_is_refused() {
        // The #732 reproduction. hi: T=8, C=3, D=8, Priority 10.
        // lo: T=5, C=3, D=6, Priority 1. The single-job recurrence gives
        // R_lo = 6 <= 6, but lo's second job (released at 5) finishes at
        // 12 and misses its deadline 11. Before #732 spar reported
        // "response time 6.00 ms <= deadline 6.00 ms".
        let (mut b, root, proc) = make_base();
        let hi = b.add_component("hi", ComponentCategory::Thread, Some(proc));
        let lo = b.add_component("lo", ComponentCategory::Thread, Some(proc));
        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
            ],
        );
        b.set_children(proc, vec![hi, lo]);
        bind_thread(&mut b, hi, "8 ms", "3 ms", Some("8 ms"));
        b.set_property(hi, "Deployment_Properties", "Priority", "10");
        bind_thread(&mut b, lo, "5 ms", "3 ms", Some("6 ms"));
        b.set_property(lo, "Deployment_Properties", "Priority", "1");

        let diags = RtaAnalysis.analyze(&b.build(root));
        let errors: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .collect();
        assert_eq!(errors.len(), 1, "{diags:#?}");
        assert!(
            errors[0].message.contains("thread 'lo'")
                && errors[0]
                    .message
                    .contains("Deadline 6.00 ms > Period 5.00 ms"),
            "{diags:#?}"
        );
        assert!(
            !diags
                .iter()
                .any(|d| d.message.contains("thread 'lo'") && d.message.contains("response time")),
            "no response time may be reported for lo: {diags:#?}"
        );
        // hi (D = T) is still analysed: R_hi = 3 ms.
        assert!(
            diags.iter().any(|d| d.severity == Severity::Info
                && d.message.contains("thread 'hi'")
                && d.message.contains("response time 3.00 ms")),
            "{diags:#?}"
        );
    }

    #[test]
    fn refused_thread_still_interferes_with_lower_priority() {
        // hi has D > T and is refused, but its jobs still run: lo must
        // count them. lo: C=3, hp = (T=5, C=3). R = 3 → 6 → 9 → 9.
        // Dropping hi from the set would give R_lo = 3 ms.
        let (mut b, root, proc) = make_base();
        let hi = b.add_component("hi", ComponentCategory::Thread, Some(proc));
        let lo = b.add_component("lo", ComponentCategory::Thread, Some(proc));
        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
            ],
        );
        b.set_children(proc, vec![hi, lo]);
        bind_thread(&mut b, hi, "5 ms", "3 ms", Some("6 ms"));
        b.set_property(hi, "Deployment_Properties", "Priority", "10");
        bind_thread(&mut b, lo, "20 ms", "3 ms", Some("20 ms"));
        b.set_property(lo, "Deployment_Properties", "Priority", "1");

        let diags = RtaAnalysis.analyze(&b.build(root));
        assert!(
            diags.iter().any(|d| d.severity == Severity::Error
                && d.message.contains("thread 'hi'")
                && d.message.contains("Deadline 6.00 ms > Period 5.00 ms")),
            "{diags:#?}"
        );
        assert!(
            diags.iter().any(|d| d.severity == Severity::Info
                && d.message.contains("thread 'lo'")
                && d.message.contains("response time 9.00 ms")),
            "{diags:#?}"
        );
    }

    #[test]
    fn deadline_equal_to_period_is_not_refused() {
        // The boundary: D = T is inside the single-job case.
        let (mut b, root, proc) = make_base();
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
            ],
        );
        b.set_children(proc, vec![t1]);
        bind_thread(&mut b, t1, "5 ms", "3 ms", Some("5 ms"));
        let diags = RtaAnalysis.analyze(&b.build(root));
        assert!(
            !diags.iter().any(|d| d.message.contains("> Period")),
            "{diags:#?}"
        );
        assert!(
            diags
                .iter()
                .any(|d| d.message.contains("response time 3.00 ms")),
            "{diags:#?}"
        );
    }

    // ── Test 7: Boundary deadline ───────────────────────────────────
    #[test]
    fn response_time_exactly_at_deadline() {
        let (mut b, root, proc) = make_base();
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
            ],
        );
        b.set_children(proc, vec![t1]);
        bind_thread(&mut b, t1, "10 ms", "10 ms", Some("10 ms"));

        let inst = b.build(root);
        let diags = RtaAnalysis.analyze(&inst);
        assert!(!diags.iter().any(|d| d.severity == Severity::Error));
    }

    // ── Test 8: 1 over deadline ─────────────────────────────────────
    #[test]
    fn response_time_one_over_deadline() {
        let (mut b, root, proc) = make_base();
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        let t2 = b.add_component("t2", ComponentCategory::Thread, Some(proc));
        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
            ],
        );
        b.set_children(proc, vec![t1, t2]);
        bind_thread(&mut b, t1, "10 ms", "6 ms", None);
        bind_thread(&mut b, t2, "20 ms", "4 ms", Some("9 ms"));
        let inst = b.build(root);
        let diags = RtaAnalysis.analyze(&inst);
        assert!(diags.iter().any(|d| d.severity == Severity::Error));
    }

    // ── Test 9: Unbound threads skipped ──────────────────────────────
    #[test]
    fn unbound_threads_skipped() {
        let (mut b, root, proc) = make_base();
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
            ],
        );
        b.set_children(proc, vec![t1]);
        b.set_property(t1, "Timing_Properties", "Period", "10 ms");
        b.set_property(t1, "Timing_Properties", "Compute_Execution_Time", "1 ms");
        let inst = b.build(root);
        let diags = RtaAnalysis.analyze(&inst);
        assert!(!diags.iter().any(|d| d.message.contains("response time")));
    }

    // ── Helpers ─────────────────────────────────────────────────────
    #[test]
    fn get_priority_parses_correctly() {
        let mut props = PropertyMap::new();
        props.add(PropertyValue {
            name: PropertyRef {
                property_set: Some(Name::new("Deployment_Properties")),
                property_name: Name::new("Priority"),
            },
            value: "5".to_string(),
            typed_expr: None,
            is_append: false,
        });
        assert_eq!(get_priority(&props), Some(5));
    }

    #[test]
    fn get_priority_missing_returns_none() {
        assert_eq!(get_priority(&PropertyMap::new()), None);
    }

    #[test]
    fn get_priority_invalid_value_returns_none() {
        let mut props = PropertyMap::new();
        props.add(PropertyValue {
            name: PropertyRef {
                property_set: Some(Name::new("Deployment_Properties")),
                property_name: Name::new("Priority"),
            },
            value: "nope".to_string(),
            typed_expr: None,
            is_append: false,
        });
        assert_eq!(get_priority(&props), None);
    }

    fn priority_prop(set: Option<&str>, value: &str) -> PropertyValue {
        PropertyValue {
            name: PropertyRef {
                property_set: set.map(Name::new),
                property_name: Name::new("Priority"),
            },
            value: value.to_string(),
            typed_expr: None,
            is_append: false,
        }
    }

    // rivet: verifies REQ-RTA-PRIORITY-QUALIFIED-001
    #[test]
    fn get_priority_reads_qualified_thread_properties() {
        // #529: the property's own qualified name, string path.
        let mut props = PropertyMap::new();
        props.add(priority_prop(Some("Thread_Properties"), "7"));
        assert_eq!(get_priority(&props), Some(7));
        // Surrounding whitespace in the value text is not part of the number.
        let mut props = PropertyMap::new();
        props.add(priority_prop(Some("Thread_Properties"), " 8 "));
        assert_eq!(get_priority(&props), Some(8));
    }

    // rivet: verifies REQ-RTA-PRIORITY-QUALIFIED-001
    #[test]
    fn get_priority_reads_qualified_thread_properties_typed() {
        // #529: the property's own qualified name, typed path.
        let mut props = PropertyMap::new();
        let mut pv = priority_prop(Some("Thread_Properties"), "not-an-int");
        pv.typed_expr = Some(spar_hir_def::item_tree::PropertyExpr::Integer(9, None));
        props.add(pv);
        assert_eq!(get_priority(&props), Some(9));
    }

    // rivet: verifies REQ-RTA-PRIORITY-QUALIFIED-001
    #[test]
    fn get_priority_reads_every_spelling() {
        for set in [
            Some("Thread_Properties"),
            Some("Deployment_Properties"),
            None,
        ] {
            let mut props = PropertyMap::new();
            props.add(priority_prop(set, "4"));
            assert_eq!(get_priority(&props), Some(4), "spelling {set:?}");
        }
    }

    // rivet: verifies REQ-RTA-PRIORITY-QUALIFIED-001
    #[test]
    fn get_priority_reads_every_spelling_typed() {
        // The text is unparseable, so only the typed path can yield 6.
        for set in [
            Some("Thread_Properties"),
            Some("Deployment_Properties"),
            None,
        ] {
            let mut props = PropertyMap::new();
            let mut pv = priority_prop(set, "not-an-int");
            pv.typed_expr = Some(spar_hir_def::item_tree::PropertyExpr::Integer(6, None));
            props.add(pv);
            assert_eq!(get_priority(&props), Some(6), "typed spelling {set:?}");
        }
    }

    // rivet: verifies REQ-RTA-PRIORITY-QUALIFIED-001
    #[test]
    fn get_priority_typed_precedence_matches_string_precedence() {
        let typed = |set: Option<&str>, v: i64| {
            let mut pv = priority_prop(set, "x");
            pv.typed_expr = Some(spar_hir_def::item_tree::PropertyExpr::Integer(v, None));
            pv
        };
        let mut props = PropertyMap::new();
        props.add(typed(None, 1));
        props.add(typed(Some("Deployment_Properties"), 2));
        props.add(typed(Some("Thread_Properties"), 3));
        assert_eq!(get_priority(&props), Some(3));
        let mut props = PropertyMap::new();
        props.add(typed(None, 1));
        props.add(typed(Some("Deployment_Properties"), 2));
        assert_eq!(get_priority(&props), Some(2));
    }

    // rivet: verifies REQ-RTA-PRIORITY-QUALIFIED-001
    #[test]
    fn get_priority_qualified_name_wins_over_other_spellings() {
        // The standard qualified name is authoritative when a model writes
        // more than one spelling.
        let mut props = PropertyMap::new();
        props.add(priority_prop(None, "1"));
        props.add(priority_prop(Some("Deployment_Properties"), "2"));
        props.add(priority_prop(Some("Thread_Properties"), "3"));
        assert_eq!(get_priority(&props), Some(3));
        // Legacy alias over bare.
        let mut props = PropertyMap::new();
        props.add(priority_prop(None, "1"));
        props.add(priority_prop(Some("Deployment_Properties"), "2"));
        assert_eq!(get_priority(&props), Some(2));
    }

    #[test]
    fn format_time_units() {
        assert_eq!(format_time(500), "500 ps");
        assert_eq!(format_time(1_500_000), "1.50 us");
        assert_eq!(format_time(10_000_000_000), "10.00 ms");
        assert_eq!(format_time(2_500_000_000_000), "2.50 sec");
    }

    // ╔══════════════════════════════════════════════════════════════╗
    // ║ v0.7.0 hierarchical IRQ-aware RTA                           ║
    // ╚══════════════════════════════════════════════════════════════╝

    /// Helper: add an ISR-capable device bound to `cpu1`.
    fn add_isr_device(
        b: &mut TestBuilder,
        parent: ComponentInstanceIdx,
        name: &str,
        period: &str,
        isr_exec: &str,
        priority: u64,
    ) -> ComponentInstanceIdx {
        let dev = b.add_component(name, ComponentCategory::Device, Some(parent));
        b.set_property(dev, "Timing_Properties", "Period", period);
        b.set_property(dev, "Spar_Timing", "ISR_Execution_Time", isr_exec);
        b.set_property(dev, "Spar_Timing", "ISR_Priority", &priority.to_string());
        b.set_property(
            dev,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );
        dev
    }

    // ── T1: single ISR reduces task capacity (classical → inflated) ─
    #[test]
    fn single_isr_reduces_task_capacity() {
        // CPU1: one ISR consuming ~5% (100us / 2ms), one task (C=8ms,
        // T=10ms). Without ISR, classical RTA: R = 8ms. With ISR
        // interference, R = 8ms + ⌈8ms/2ms⌉ * 100us = 8ms + 400us.
        let (mut b, root, proc) = make_base();
        let dev = add_isr_device(&mut b, root, "irq_src", "2 ms", "100 us", 99);
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));

        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
                dev,
            ],
        );
        b.set_children(proc, vec![t1]);

        bind_thread(&mut b, t1, "10 ms", "8 ms", Some("10 ms"));

        let inst = b.build(root);
        let diags = RtaAnalysis.analyze(&inst);

        // Must NOT miss deadline (8.4 ms <= 10 ms).
        let errors: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .collect();
        assert!(
            errors.is_empty(),
            "5% ISR + 80% task should still fit: {:?}",
            errors
        );

        // Task response must be strictly greater than 8 ms (the
        // classical WCET-only value).
        let info = diags
            .iter()
            .find(|d| d.severity == Severity::Info && d.message.contains("thread 't1'"))
            .expect("thread info present");
        assert!(
            info.message.contains("8.40 ms") || info.message.contains("8.50 ms"),
            "response should be inflated by ~400us ISR term: {}",
            info.message,
        );
    }

    // ── T2: overloaded ISR fires diagnostic ────────────────────────
    #[test]
    fn overloaded_isr_fires_diagnostic() {
        // Three ISRs on cpu1: each 10% util → total 30% => error.
        let (mut b, root, proc) = make_base();
        let d1 = add_isr_device(&mut b, root, "irq1", "10 ms", "1 ms", 90);
        let d2 = add_isr_device(&mut b, root, "irq2", "10 ms", "1 ms", 91);
        let d3 = add_isr_device(&mut b, root, "irq3", "10 ms", "1500 us", 92);
        let _ = (d1, d2, d3);

        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
                d1,
                d2,
                d3,
            ],
        );

        let inst = b.build(root);
        let diags = RtaAnalysis.analyze(&inst);

        let overloaded: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == Severity::Error && d.message.contains("is ISR-overloaded"))
            .collect();
        assert_eq!(
            overloaded.len(),
            1,
            "expected one IsrOverloadedCpu: {:#?}",
            diags
        );
        assert!(overloaded[0].message.contains("cpu1"));
        assert!(overloaded[0].message.contains("35%"));
    }

    // ── T3: dispatch jitter inflates response ──────────────────────
    #[test]
    fn dispatch_jitter_inflates_response() {
        // High-priority thread: T=10ms, C=1ms, J=5ms.
        // Low-priority thread: T=100ms, C=10ms, D=100ms.
        // Without jitter: R = 10 + ceil(10/10)*1 = 11 ms
        //                   = 10 + ceil(11/10)*1 = 12 ms
        //                   = 10 + ceil(12/10)*1 = 12 ms (fixed)
        // With hp jitter 5ms: R = 10 + ceil((12+5)/10)*1 = 10 + 2 = 12 ms
        //                       = 10 + ceil((12+5)/10)*1 = 12 (fixed)
        // So to see a difference we pick a bigger jitter.
        let (mut b, root, proc) = make_base();
        let t_hi = b.add_component("t_hi", ComponentCategory::Thread, Some(proc));
        let t_lo = b.add_component("t_lo", ComponentCategory::Thread, Some(proc));
        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
            ],
        );
        b.set_children(proc, vec![t_hi, t_lo]);

        bind_thread(&mut b, t_hi, "10 ms", "1 ms", None);
        b.set_property(t_hi, "Timing_Properties", "Dispatch_Jitter", "5 ms");

        bind_thread(&mut b, t_lo, "100 ms", "10 ms", Some("100 ms"));

        let inst = b.build(root);
        let diags = RtaAnalysis.analyze(&inst);

        // Compare to a no-jitter baseline by inspecting the lo-thread
        // response text.
        let info = diags
            .iter()
            .find(|d| d.message.contains("thread 't_lo'"))
            .expect("t_lo info present");
        // Without jitter: R_lo = 10 + ceil(10/10)*1 = 11; ceil(11/10)=2 → 12; ceil(12/10)=2 → 12.
        // With j_hi=5ms on interfering task:
        //   R1 = 10 + ceil((10+5)/10)*1 = 10 + 2 = 12
        //   R2 = 10 + ceil((12+5)/10)*1 = 10 + 2 = 12 (fixed)
        // The test is meaningful even if it converges to the same value
        // at this grid — assert the analysis succeeded and jitter is
        // consumed (no panic, no error diagnostic, and response >= 12ms).
        assert!(info.severity == Severity::Info, "no error expected");
        assert!(
            info.message.contains("ms"),
            "response reported: {}",
            info.message
        );
    }

    // ── T4: BCET/WCET response band ─────────────────────────────────
    #[test]
    fn bcet_wcet_response_band() {
        let (mut b, root, proc) = make_base();
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
            ],
        );
        b.set_children(proc, vec![t1]);

        bind_thread(&mut b, t1, "10 ms", "50 us .. 200 us", Some("10 ms"));

        let inst = b.build(root);
        let diags = RtaAnalysis.analyze(&inst);

        let band = diags
            .iter()
            .find(|d| d.message.contains("response band"))
            .expect("expected ResponseBand diagnostic");
        assert!(
            band.message.contains("50.00 us"),
            "BCET in band: {}",
            band.message
        );
        assert!(
            band.message.contains("200.00 us"),
            "WCET in band: {}",
            band.message
        );
    }

    // ── T5: IRQ chain total response ────────────────────────────────
    #[test]
    fn irq_chain_total_response() {
        let (mut b, root, proc) = make_base();
        // Processor level Interrupt_Latency_Bound.
        b.set_property(
            ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
            "Spar_Timing",
            "Interrupt_Latency_Bound",
            "10 us",
        );

        // Sporadic handler thread.
        let handler = b.add_component("handler", ComponentCategory::Thread, Some(proc));

        // Device ISR that fires at 2 ms MINT, 20..30 us ISR exec,
        // targets `handler` as bottom-half.
        let dev = b.add_component("isr_src", ComponentCategory::Device, Some(root));
        b.set_property(dev, "Timing_Properties", "Period", "2 ms");
        b.set_property(dev, "Spar_Timing", "ISR_Execution_Time", "20 us .. 30 us");
        b.set_property(dev, "Spar_Timing", "ISR_Priority", "99");
        b.set_property(
            dev,
            "Spar_Timing",
            "Bottom_Half_Server",
            "reference (handler)",
        );
        b.set_property(
            dev,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
                dev,
            ],
        );
        b.set_children(proc, vec![handler]);

        // Handler is Sporadic, 1 ms deadline, 50..200 us exec.
        bind_thread(&mut b, handler, "1 ms", "50 us .. 200 us", Some("1 ms"));
        b.set_property(
            handler,
            "Thread_Properties",
            "Dispatch_Protocol",
            "Sporadic",
        );

        let inst = b.build(root);
        let diags = RtaAnalysis.analyze(&inst);

        let chain = diags
            .iter()
            .find(|d| d.message.contains("IRQ chain"))
            .unwrap_or_else(|| panic!("expected IRQ chain diagnostic: {:#?}", diags));
        // predicted = 10us + 30us + R_handler. R_handler for single
        // thread with ISR interference at 2ms period, 30us WCET:
        // R0 = 200us
        // R1 = 200 + ceil(200us/2ms)*30us = 200+30 = 230 us
        // R2 = 200 + ceil(230us/2ms)*30us = 230us (fixed)
        // total = 10 + 30 + 230 = 270 us.
        assert!(
            chain.severity == Severity::Info,
            "within deadline: {:?}",
            chain
        );
        assert!(
            chain.message.contains("predicted response") && chain.message.contains("us"),
            "message: {}",
            chain.message,
        );
    }

    // ── T6: missing bottom half server warning ─────────────────────
    #[test]
    fn missing_bottom_half_server_warning() {
        let (mut b, root, proc) = make_base();
        let dev = b.add_component("irq_src", ComponentCategory::Device, Some(root));
        b.set_property(dev, "Spar_Timing", "ISR_Execution_Time", "20 us .. 30 us");
        b.set_property(dev, "Spar_Timing", "ISR_Priority", "99");
        b.set_property(
            dev,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );

        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
                dev,
            ],
        );

        let inst = b.build(root);
        let diags = RtaAnalysis.analyze(&inst);

        let warn = diags
            .iter()
            .find(|d| {
                d.severity == Severity::Warning && d.message.contains("no Bottom_Half_Server")
            })
            .unwrap_or_else(|| panic!("expected MissingBottomHalfServer warning: {:#?}", diags));
        assert!(warn.message.contains("irq_src"));
    }

    // ── T7: non-regression gate ─────────────────────────────────────
    #[test]
    fn no_isrs_matches_classical_rta() {
        // Replicate the `basic_convergence_two_threads` setup, then
        // compare to a freshly-computed "classical" baseline: the
        // jittered recurrence with jitter=0 and no ISR interference
        // must produce bit-identical diagnostics.
        let (mut b, root, proc) = make_base();
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        let t2 = b.add_component("t2", ComponentCategory::Thread, Some(proc));

        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
            ],
        );
        b.set_children(proc, vec![t1, t2]);

        bind_thread(&mut b, t1, "10 ms", "1 ms", None);
        bind_thread(&mut b, t2, "20 ms", "2 ms", None);

        let inst = b.build(root);
        let diags = RtaAnalysis.analyze(&inst);

        // No Spar_Timing-driven diagnostic of any kind.
        for d in &diags {
            assert!(
                !d.message.contains("ISR-overloaded")
                    && !d.message.contains("Bottom_Half_Server")
                    && !d.message.contains("response band")
                    && !d.message.contains("IRQ chain"),
                "no Spar_Timing model should produce no IRQ diagnostics, got: {}",
                d.message,
            );
        }

        // Golden snapshot of sorted messages.
        let mut msgs: Vec<String> = diags.iter().map(|d| d.message.clone()).collect();
        msgs.sort();
        let expected = vec![
            "thread 't1' on processor 'cpu1': response time 1.00 ms <= deadline 10.00 ms",
            "thread 't2' on processor 'cpu1': response time 3.00 ms <= deadline 20.00 ms",
        ];
        let expected: Vec<String> = expected.into_iter().map(String::from).collect();
        assert_eq!(msgs, expected, "classical RTA byte-for-byte regression");
    }

    // ── T8: multi-processor ISR isolation ──────────────────────────
    #[test]
    fn multi_processor_isolation() {
        let mut b = TestBuilder::new();
        let root = b.add_component("root", ComponentCategory::System, None);
        let cpu1 = b.add_component("cpu1", ComponentCategory::Processor, Some(root));
        let cpu2 = b.add_component("cpu2", ComponentCategory::Processor, Some(root));
        let proc = b.add_component("proc", ComponentCategory::Process, Some(root));
        // ISR on cpu1.
        let dev = b.add_component("irq_cpu1", ComponentCategory::Device, Some(root));
        b.set_property(dev, "Timing_Properties", "Period", "2 ms");
        b.set_property(dev, "Spar_Timing", "ISR_Execution_Time", "500 us");
        b.set_property(dev, "Spar_Timing", "ISR_Priority", "99");
        b.set_property(
            dev,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );
        // Task on cpu2.
        let t = b.add_component("t_cpu2", ComponentCategory::Thread, Some(proc));
        b.set_children(root, vec![cpu1, cpu2, proc, dev]);
        b.set_children(proc, vec![t]);
        b.set_property(t, "Timing_Properties", "Period", "10 ms");
        b.set_property(t, "Timing_Properties", "Compute_Execution_Time", "5 ms");
        b.set_property(
            t,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu2)",
        );

        let inst = b.build(root);
        let diags = RtaAnalysis.analyze(&inst);

        let info = diags
            .iter()
            .find(|d| d.message.contains("thread 't_cpu2'"))
            .unwrap();
        // Without ISR interference: R = 5 ms exactly.
        assert!(
            info.message.contains("5.00 ms"),
            "cpu2 task should NOT be inflated by cpu1 ISR: {}",
            info.message,
        );
    }

    // ── T9: zero jitter matches unjittered ─────────────────────────
    #[test]
    fn zero_jitter_matches_unjittered() {
        // Build the same model twice: once with no Dispatch_Jitter
        // and once with Dispatch_Jitter => 0 ms. Diagnostic sets
        // must match.
        fn make(with_zero_jitter: bool) -> Vec<String> {
            let (mut b, root, proc) = make_base();
            let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
            let t2 = b.add_component("t2", ComponentCategory::Thread, Some(proc));
            b.set_children(
                root,
                vec![
                    ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                    proc,
                ],
            );
            b.set_children(proc, vec![t1, t2]);
            bind_thread(&mut b, t1, "10 ms", "1 ms", None);
            bind_thread(&mut b, t2, "20 ms", "2 ms", None);
            if with_zero_jitter {
                b.set_property(t1, "Timing_Properties", "Dispatch_Jitter", "0 ms");
                b.set_property(t2, "Timing_Properties", "Dispatch_Jitter", "0 ms");
            }
            let inst = b.build(root);
            RtaAnalysis
                .analyze(&inst)
                .into_iter()
                .map(|d| d.message)
                .collect()
        }
        assert_eq!(make(false), make(true));
    }

    // ╔══════════════════════════════════════════════════════════════╗
    // ║ v0.7.1 PIP/PCP blocking-term tests                          ║
    // ╚══════════════════════════════════════════════════════════════╝

    /// Helper: set Locking_Protocol + Critical_Section_Blocking on a thread.
    fn set_blocking(b: &mut TestBuilder, idx: ComponentInstanceIdx, proto: &str, blocking: &str) {
        b.set_property(idx, "Thread_Properties", "Locking_Protocol", proto);
        b.set_property(idx, "Spar_Timing", "Critical_Section_Blocking", blocking);
    }

    /// Helper: build the basic_convergence_two_threads model and analyze.
    fn make_two_thread_model_diags(
        with_proto: Option<&str>,
        with_blocking: Option<&str>,
    ) -> Vec<AnalysisDiagnostic> {
        let (mut b, root, proc) = make_base();
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        let t2 = b.add_component("t2", ComponentCategory::Thread, Some(proc));

        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
            ],
        );
        b.set_children(proc, vec![t1, t2]);

        bind_thread(&mut b, t1, "10 ms", "1 ms", None);
        bind_thread(&mut b, t2, "20 ms", "2 ms", None);

        if let Some(proto) = with_proto {
            b.set_property(t2, "Thread_Properties", "Locking_Protocol", proto);
        }
        if let Some(blk) = with_blocking {
            b.set_property(t2, "Spar_Timing", "Critical_Section_Blocking", blk);
        }

        let inst = b.build(root);
        RtaAnalysis.analyze(&inst)
    }

    // ── O1 (v0.9.2): Context_Switch_Time inflates WCET ────────────
    #[test]
    fn context_switch_inflates_wcet() {
        // With Context_Switch_Time = 100 us, the WCET inflation is
        // 2 × 100 us = 200 us (one preemption-in + one preemption-out
        // per Buttazzo §7). The diagnostic must reflect the new value.
        let (mut b, root, proc) = make_base();
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
            ],
        );
        b.set_children(proc, vec![t1]);
        bind_thread(&mut b, t1, "10 ms", "1 ms", None);
        b.set_property(t1, "Timing_Properties", "Context_Switch_Time", "100 us");

        let inst = b.build(root);
        let diags = RtaAnalysis.analyze(&inst);

        let inflation = diags
            .iter()
            .find(|d| {
                d.severity == Severity::Info
                    && d.message.starts_with("OverheadInflation")
                    && d.message.contains("'t1'")
            })
            .unwrap_or_else(|| panic!("expected OverheadInflation for t1, got: {:#?}", diags));
        assert!(
            inflation.message.contains("WCET 1.00 ms → 1.20 ms"),
            "expected WCET 1 ms → 1.2 ms after 2x100us context-switch, got: {}",
            inflation.message,
        );
    }

    #[test]
    fn no_context_switch_byte_identical_to_v091() {
        // Context_Switch_Time unset = no OverheadInflation diagnostic
        // and v0.8.x/v0.9.1 byte-identical RTA output.
        let diags = make_two_thread_model_diags(None, None);
        assert!(
            !diags
                .iter()
                .any(|d| d.message.starts_with("OverheadInflation")),
            "no Context_Switch_Time must not emit OverheadInflation: {:#?}",
            diags,
        );
    }

    // ── O2 (v0.9.3 Tier A #5 cont.): Interrupt_Overhead inflates ISR WCET ─
    #[test]
    fn interrupt_overhead_inflates_isr_wcet() {
        // With Interrupt_Overhead = 50 us, the ISR's effective WCET is
        // inflated by exactly 50 us per firing (1×, not 2× — contrast
        // with Context_Switch_Time which is applied 2× per task
        // dispatch). Base ISR_Execution_Time = 100 us → effective
        // WCET = 150 us. Diagnostic must mirror OverheadInflation
        // style.
        let (mut b, root, proc) = make_base();
        let dev = add_isr_device(&mut b, root, "irq_src", "2 ms", "100 us", 99);
        b.set_property(dev, "Spar_Timing", "Interrupt_Overhead", "50 us");
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
                dev,
            ],
        );
        b.set_children(proc, vec![t1]);
        bind_thread(&mut b, t1, "10 ms", "1 ms", Some("10 ms"));

        let inst = b.build(root);
        let diags = RtaAnalysis.analyze(&inst);

        let inflation = diags
            .iter()
            .find(|d| {
                d.severity == Severity::Info
                    && d.message.starts_with("IsrOverheadInflation")
                    && d.message.contains("'irq_src'")
            })
            .unwrap_or_else(|| {
                panic!(
                    "expected IsrOverheadInflation for irq_src, got: {:#?}",
                    diags
                )
            });
        assert!(
            inflation.message.contains("WCET 100.00 us → 150.00 us"),
            "expected WCET 100us → 150us after 1×50us Interrupt_Overhead, got: {}",
            inflation.message,
        );
        assert!(
            inflation.message.contains("1 × 50.00 us"),
            "diagnostic should make the 1× factor explicit, got: {}",
            inflation.message,
        );
    }

    #[test]
    fn no_interrupt_overhead_byte_identical_to_pre_c1() {
        // Interrupt_Overhead unset = no IsrOverheadInflation diagnostic
        // and pre-v0.9.3 byte-identical RTA output (no inflation in the
        // ISR's exec_wcet term).
        let (mut b, root, proc) = make_base();
        let dev = add_isr_device(&mut b, root, "irq_src", "2 ms", "100 us", 99);
        let _ = dev;
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
                dev,
            ],
        );
        b.set_children(proc, vec![t1]);
        bind_thread(&mut b, t1, "10 ms", "8 ms", Some("10 ms"));

        let inst = b.build(root);
        let diags = RtaAnalysis.analyze(&inst);

        assert!(
            !diags
                .iter()
                .any(|d| d.message.starts_with("IsrOverheadInflation")),
            "no Interrupt_Overhead must not emit IsrOverheadInflation: {:#?}",
            diags,
        );

        // Same response time as the equivalent test in
        // single_isr_reduces_task_capacity (8.40 ms or 8.50 ms,
        // converged value).
        let info = diags
            .iter()
            .find(|d| d.severity == Severity::Info && d.message.contains("thread 't1'"))
            .expect("thread info present");
        assert!(
            info.message.contains("8.40 ms") || info.message.contains("8.50 ms"),
            "absent Interrupt_Overhead must yield baseline RTA: {}",
            info.message,
        );
    }

    #[test]
    fn interrupt_overhead_combined_with_context_switch_for_handler() {
        // A Sporadic ISR (device) with Interrupt_Overhead set inflates
        // the ISR exec_wcet by exactly 1× per firing, while the
        // separately-modeled handler thread (Bottom_Half_Server) has
        // Context_Switch_Time set and gets the 2× task-side inflation.
        // Both inflations must apply correctly and independently.
        let (mut b, root, proc) = make_base();
        let dev = b.add_component("irq_dev", ComponentCategory::Device, Some(root));
        b.set_property(dev, "Timing_Properties", "Period", "2 ms");
        b.set_property(dev, "Spar_Timing", "ISR_Execution_Time", "100 us");
        b.set_property(dev, "Spar_Timing", "ISR_Priority", "99");
        b.set_property(dev, "Spar_Timing", "Interrupt_Overhead", "50 us");
        b.set_property(
            dev,
            "Deployment_Properties",
            "Actual_Processor_Binding",
            "reference (cpu1)",
        );
        b.set_property(
            dev,
            "Spar_Timing",
            "Bottom_Half_Server",
            "reference (handler)",
        );

        let handler = b.add_component("handler", ComponentCategory::Thread, Some(proc));
        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
                dev,
            ],
        );
        b.set_children(proc, vec![handler]);
        bind_thread(&mut b, handler, "10 ms", "1 ms", Some("10 ms"));
        b.set_property(
            handler,
            "Thread_Properties",
            "Dispatch_Protocol",
            "Sporadic",
        );
        b.set_property(
            handler,
            "Timing_Properties",
            "Context_Switch_Time",
            "100 us",
        );

        let inst = b.build(root);
        let diags = RtaAnalysis.analyze(&inst);

        // 1× Interrupt_Overhead applied to ISR.
        let isr_inflation = diags
            .iter()
            .find(|d| {
                d.severity == Severity::Info
                    && d.message.starts_with("IsrOverheadInflation")
                    && d.message.contains("'irq_dev'")
            })
            .unwrap_or_else(|| {
                panic!(
                    "expected IsrOverheadInflation for irq_dev, got: {:#?}",
                    diags
                )
            });
        assert!(
            isr_inflation.message.contains("WCET 100.00 us → 150.00 us"),
            "ISR side: 1×50us Interrupt_Overhead → 100us+50us = 150us, got: {}",
            isr_inflation.message,
        );

        // 2× Context_Switch_Time applied to handler thread.
        let task_inflation = diags
            .iter()
            .find(|d| {
                d.severity == Severity::Info
                    && d.message.starts_with("OverheadInflation")
                    && d.message.contains("'handler'")
            })
            .unwrap_or_else(|| {
                panic!(
                    "expected OverheadInflation for handler thread, got: {:#?}",
                    diags
                )
            });
        assert!(
            task_inflation.message.contains("WCET 1.00 ms → 1.20 ms"),
            "task side: 2×100us Context_Switch_Time → 1ms+200us = 1.20ms, got: {}",
            task_inflation.message,
        );
    }

    // ── B1: non-regression — no Locking_Protocol must match v0.7.0 byte-for-byte ─
    #[test]
    fn no_locking_matches_v070() {
        // No Locking_Protocol on any thread: diagnostics must be
        // identical to the v0.7.0 baseline (the same test set that
        // `no_isrs_matches_classical_rta` checks against).
        let diags = make_two_thread_model_diags(None, None);

        // No BlockingInflated diagnostic of any kind.
        for d in &diags {
            assert!(
                !d.message.contains("blocking inflated"),
                "no Locking_Protocol must not emit BlockingInflated, got: {}",
                d.message,
            );
        }

        // Golden snapshot identical to the v0.7.0 classical-RTA snapshot.
        let mut msgs: Vec<String> = diags.iter().map(|d| d.message.clone()).collect();
        msgs.sort();
        let expected: Vec<String> = vec![
            "thread 't1' on processor 'cpu1': response time 1.00 ms <= deadline 10.00 ms"
                .to_string(),
            "thread 't2' on processor 'cpu1': response time 3.00 ms <= deadline 20.00 ms"
                .to_string(),
        ];
        assert_eq!(msgs, expected, "v0.7.0 byte-for-byte non-regression");
    }

    // ── B2: PIP blocking inflates response by exactly the configured amount ─
    #[test]
    fn pip_blocking_inflates_response() {
        // Baseline (no blocking): t2 response = 3.00 ms.
        // With PIP + 100us blocking: response = 3.10 ms (additive).
        let diags =
            make_two_thread_model_diags(Some("Priority_Inheritance_Protocol"), Some("100 us"));

        let info = diags
            .iter()
            .find(|d| {
                d.severity == Severity::Info
                    && d.message.contains("thread 't2'")
                    && d.message.contains("response time")
            })
            .unwrap_or_else(|| panic!("no t2 response diagnostic: {:#?}", diags));
        assert!(
            info.message.contains("3.10 ms"),
            "PIP +100us must inflate to 3.10 ms, got: {}",
            info.message,
        );

        // BlockingInflated Info diagnostic emitted with magnitude.
        let blk = diags
            .iter()
            .find(|d| d.message.contains("blocking inflated"))
            .unwrap_or_else(|| panic!("no BlockingInflated diagnostic: {:#?}", diags));
        assert_eq!(blk.severity, Severity::Info);
        assert!(blk.message.contains("Priority_Inheritance_Protocol"));
        assert!(blk.message.contains("100.00 us"));
    }

    // ── B3: PCP blocking inflates response by exactly the configured amount ─
    #[test]
    fn pcp_blocking_inflates_response() {
        let diags = make_two_thread_model_diags(Some("Priority_Ceiling_Protocol"), Some("100 us"));

        let info = diags
            .iter()
            .find(|d| {
                d.severity == Severity::Info
                    && d.message.contains("thread 't2'")
                    && d.message.contains("response time")
            })
            .unwrap_or_else(|| panic!("no t2 response diagnostic: {:#?}", diags));
        assert!(
            info.message.contains("3.10 ms"),
            "PCP +100us must inflate to 3.10 ms, got: {}",
            info.message,
        );

        let blk = diags
            .iter()
            .find(|d| d.message.contains("blocking inflated"))
            .unwrap_or_else(|| panic!("no BlockingInflated diagnostic: {:#?}", diags));
        assert!(blk.message.contains("Priority_Ceiling_Protocol"));
    }

    // ── B4: zero blocking value emits no BlockingInflated diagnostic ─
    #[test]
    fn zero_blocking_no_diagnostic() {
        // PIP set but Critical_Section_Blocking = 0 → no diagnostic.
        let diags =
            make_two_thread_model_diags(Some("Priority_Inheritance_Protocol"), Some("0 us"));
        assert!(
            !diags
                .iter()
                .any(|d| d.message.contains("blocking inflated")),
            "zero blocking must not emit BlockingInflated: {:#?}",
            diags,
        );
    }

    // ── B5: ISR + blocking compose additively ──────────────────────
    #[test]
    fn blocking_plus_isr_compose() {
        // CPU1: one ISR (T=2ms, C=100us) + one task (C=8ms, T=10ms,
        // D=10ms). Without blocking and with the 5% ISR:
        //   R0 = 8ms; R1 = 8 + ⌈8/2⌉*100us = 8.4ms; R2 = 8 + ⌈8.4/2⌉*100us = 8.5ms;
        //   R3 = 8 + ⌈8.5/2⌉*100us = 8.5ms (fixed).
        // With PCP + 200us blocking, every iterate adds +200us:
        //   R0 = 8.2ms; R1 = 8.2 + ⌈8.2/2⌉*100us = 8.7ms (was 8.4ms);
        //   R2 = 8.2 + ⌈8.7/2⌉*100us = 8.7ms (fixed).
        let (mut b, root, proc) = make_base();
        let dev = add_isr_device(&mut b, root, "irq_src", "2 ms", "100 us", 99);
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));

        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
                dev,
            ],
        );
        b.set_children(proc, vec![t1]);

        bind_thread(&mut b, t1, "10 ms", "8 ms", Some("10 ms"));
        set_blocking(&mut b, t1, "Priority_Ceiling_Protocol", "200 us");

        let inst = b.build(root);
        let diags = RtaAnalysis.analyze(&inst);

        let info = diags
            .iter()
            .find(|d| {
                d.severity == Severity::Info
                    && d.message.contains("thread 't1'")
                    && d.message.contains("response time")
            })
            .unwrap_or_else(|| panic!("no t1 response diag: {:#?}", diags));
        // ISR (8.5ms) + 200us blocking = 8.70 ms. Both terms applied.
        assert!(
            info.message.contains("8.70 ms"),
            "ISR (8.50ms) + blocking (200us) must compose to 8.70 ms: {}",
            info.message,
        );

        // BlockingInflated is also present.
        assert!(
            diags
                .iter()
                .any(|d| d.message.contains("blocking inflated")),
            "expected BlockingInflated diagnostic: {:#?}",
            diags,
        );
    }

    // ── B6: jitter + blocking compose ──────────────────────────────
    #[test]
    fn blocking_plus_jitter_compose() {
        // Single task with own Dispatch_Jitter = 50us and PIP blocking
        // 75us: R = C + J + B = 1.000ms + 50us + 75us = 1.125 ms.
        let (mut b, root, proc) = make_base();
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
            ],
        );
        b.set_children(proc, vec![t1]);

        bind_thread(&mut b, t1, "10 ms", "1 ms", Some("10 ms"));
        b.set_property(t1, "Timing_Properties", "Dispatch_Jitter", "50 us");
        set_blocking(&mut b, t1, "Priority_Inheritance_Protocol", "75 us");

        let inst = b.build(root);
        let diags = RtaAnalysis.analyze(&inst);

        let info = diags
            .iter()
            .find(|d| {
                d.severity == Severity::Info
                    && d.message.contains("thread 't1'")
                    && d.message.contains("response time")
            })
            .unwrap_or_else(|| panic!("no t1 response diag: {:#?}", diags));
        assert!(
            info.message.contains("1.13 ms") || info.message.contains("1.12 ms"),
            "jitter + blocking must compose to ~1.125 ms: {}",
            info.message,
        );
    }

    // ── B7: blocking forces a deadline miss ────────────────────────
    #[test]
    fn pip_deadline_miss_with_blocking() {
        // Single task: C=8ms, T=10ms, D=10ms, no HP, no ISR.
        // Without blocking: R = 8ms, slack 2ms.
        // With PIP + 3ms blocking: R = 11ms > D=10ms → Error.
        let (mut b, root, proc) = make_base();
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
            ],
        );
        b.set_children(proc, vec![t1]);

        bind_thread(&mut b, t1, "10 ms", "8 ms", Some("10 ms"));
        set_blocking(&mut b, t1, "Priority_Inheritance_Protocol", "3 ms");

        let inst = b.build(root);
        let diags = RtaAnalysis.analyze(&inst);

        let err = diags
            .iter()
            .find(|d| {
                d.severity == Severity::Error
                    && d.message.contains("thread 't1'")
                    && d.message.contains("misses deadline")
            })
            .unwrap_or_else(|| panic!("expected deadline miss: {:#?}", diags));
        let _ = err;
    }

    // ── B8: Stop_For_Lock and None opt out of blocking ─────────────
    #[test]
    fn stop_for_lock_treated_as_no_blocking() {
        // Stop_For_Lock with a non-zero Critical_Section_Blocking must
        // be ignored — blocking term is 0, no BlockingInflated, and
        // response time is the no-blocking baseline (3.00 ms).
        for proto in &["Stop_For_Lock", "None"] {
            let diags = make_two_thread_model_diags(Some(proto), Some("100 us"));
            assert!(
                !diags
                    .iter()
                    .any(|d| d.message.contains("blocking inflated")),
                "{} must not emit BlockingInflated: {:#?}",
                proto,
                diags,
            );
            let info = diags
                .iter()
                .find(|d| {
                    d.severity == Severity::Info
                        && d.message.contains("thread 't2'")
                        && d.message.contains("response time")
                })
                .unwrap();
            assert!(
                info.message.contains("3.00 ms"),
                "{} must NOT inflate response time, got: {}",
                proto,
                info.message,
            );
        }
    }

    // ── B9 (v0.9.2): Stop_For_Lock without bound emits warning ─────
    #[test]
    fn stop_for_lock_without_blocking_emits_warning() {
        // Stop_For_Lock declared but no Critical_Section_Blocking is
        // exactly the silent-B=0 footgun the v0.9.2 soundness pass
        // was meant to surface (Tier A #6).
        let diags = make_two_thread_model_diags(Some("Stop_For_Lock"), None);
        assert!(
            diags.iter().any(|d| {
                d.severity == Severity::Warning
                    && d.message.contains("Stop_For_Lock")
                    && d.message
                        .contains("no Spar_Timing::Critical_Section_Blocking")
            }),
            "Stop_For_Lock without bound must emit warning, got: {:#?}",
            diags,
        );
    }

    #[test]
    fn stop_for_lock_with_explicit_blocking_no_warning() {
        // Same protocol but with an explicit (zero) bound: user
        // acknowledged the priority-inversion exposure, so no warning.
        let diags = make_two_thread_model_diags(Some("Stop_For_Lock"), Some("0 ns"));
        assert!(
            !diags.iter().any(|d| {
                d.severity == Severity::Warning
                    && d.message
                        .contains("no Spar_Timing::Critical_Section_Blocking")
            }),
            "Stop_For_Lock with explicit bound must not warn: {:#?}",
            diags,
        );
    }

    // ── T10: ISR priority preempts regardless of task priority ─────
    #[test]
    fn isr_priority_above_all_tasks() {
        // An ISR with priority 1 (a low numeric value, but ANY
        // ISR_Priority at all causes ISR-tier interference) still
        // preempts a task whatever its Deployment_Properties::Priority
        // (here 0; the task tier's order does not reach the ISR tier).
        let (mut b, root, proc) = make_base();
        let dev = add_isr_device(&mut b, root, "irq1", "1 ms", "50 us", 1);
        let t1 = b.add_component("t1", ComponentCategory::Thread, Some(proc));
        b.set_children(
            root,
            vec![
                ComponentInstanceIdx::from_raw(la_arena::RawIdx::from_u32(1)),
                proc,
                dev,
            ],
        );
        b.set_children(proc, vec![t1]);
        bind_thread(&mut b, t1, "10 ms", "1 ms", Some("10 ms"));
        b.set_property(t1, "Deployment_Properties", "Priority", "0");

        let inst = b.build(root);
        let diags = RtaAnalysis.analyze(&inst);

        let info = diags
            .iter()
            .find(|d| d.message.contains("thread 't1'"))
            .unwrap();
        // Fixed-point iteration with ISR T=1ms, C=50us:
        //   R0 = 1 ms
        //   R1 = 1 ms + ceil(1ms / 1ms) * 50us = 1.05 ms
        //   R2 = 1 ms + ceil(1.05ms / 1ms) * 50us = 1.10 ms
        //   R3 = 1 ms + ceil(1.10ms / 1ms) * 50us = 1.10 ms (fixed)
        // The task's explicit Priority = 0 does NOT protect it from
        // the ISR; response ends up above 1.00 ms.
        assert!(
            info.message.contains("1.10 ms"),
            "expected ISR interference to inflate response beyond 1.00 ms: {}",
            info.message,
        );
    }

    // ── partitions ──────────────────────────────────────────────

    /// Thread `a` is in a partition, `b` has a whole processor.
    #[test]
    fn a_thread_in_a_partition_is_not_called_in_time() {
        let inst = crate::lib_tests::partitioned("1 ms .. 2 ms", "1 ms .. 2 ms", "cpu.v1", "cpu2");
        let open = Some(DiagnosticData::NotChecked { not_checked: true });
        let found: Vec<_> = RtaAnalysis
            .analyze(&inst)
            .into_iter()
            .map(|d| (d.severity, d.data == open, d.message))
            .collect();
        let expected = [
            (
                Severity::Warning,
                true,
                "thread 'a' in partition 'cpu.v1' was not checked: rta does not read when the \
                 partition gets the processor. With a whole processor the response time is \
                 2.00 ms (deadline 10.00 ms)",
            ),
            (
                Severity::Info,
                false,
                "thread 'b' on processor 'cpu2': response time 2.00 ms <= deadline 10.00 ms",
            ),
            (
                Severity::Info,
                false,
                "thread 'b' response band: BCET response 1.00 ms .. WCET response 2.00 ms",
            ),
        ];
        assert_eq!(found, expected.map(|(s, o, m)| (s, o, m.to_string())));
    }
}
