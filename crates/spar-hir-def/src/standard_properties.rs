//! Standard predefined AADL property sets (AS5506 Appendix A).
//!
//! These property sets are built-in to every AADL model and do not
//! require explicit `with` imports. They are registered automatically
//! in the [`GlobalScope`](crate::resolver::GlobalScope) so that
//! property references like `Timing_Properties::Period` resolve
//! without parsing any AADL property set files.

/// Metadata about a single standard property definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandardProperty {
    /// The property name (e.g., `"Period"`).
    pub name: &'static str,
    /// The property set this belongs to (e.g., `"Timing_Properties"`).
    pub property_set: &'static str,
    /// A human-readable description of the property's type.
    pub type_description: &'static str,
}

/// All standard predefined property set names.
///
/// Includes the AS5506 Appendix A predeclared sets plus three non-standard
/// spar-defined sets (`Spar_Timing`, `Spar_Trace`, `Spar_Network`) that
/// support IRQ-aware RTA (Track A, v0.7.0), closed-loop trace verification
/// (v0.8.0 precursor), and TSN/Ethernet WCTT analysis (Track D, v0.8.0).
/// The spar-defined sets are treated like predefined sets so they resolve
/// without explicit `with` imports.
pub const STANDARD_PROPERTY_SET_NAMES: &[&str] = &[
    "Timing_Properties",
    "Communication_Properties",
    "Memory_Properties",
    "Deployment_Properties",
    "Thread_Properties",
    "Programming_Properties",
    "Modeling_Properties",
    "AADL_Project",
    "Spar_Timing",
    "Spar_Trace",
    "Spar_Network",
    "Spar_Migration",
    "Spar_Power",
    "Spar_TSN",
    "Spar_Identity",
    "Spar_Handshake",
    "Wit",
];

// ── Timing_Properties ───────────────────────────────────────────────

const TIMING_PROPERTIES: &[(&str, &str)] = &[
    ("Period", "Time"),
    ("Deadline", "Time"),
    ("Compute_Execution_Time", "Time_Range"),
    ("Clock_Period", "Time"),
    (
        "Reference_Time",
        "list of reference (applies to processor, device)",
    ),
    ("Startup_Execution_Time", "Time_Range"),
    ("Clock_Jitter", "Time"),
    ("First_Dispatch_Time", "Time"),
    ("Dispatch_Jitter", "Time"),
    ("Dispatch_Offset", "Time"),
    ("Execution_Time", "Time_Range"),
    ("Process_Swap_Execution_Time", "Time_Range"),
];

// ── Communication_Properties ────────────────────────────────────────

const COMMUNICATION_PROPERTIES: &[(&str, &str)] = &[
    (
        "Fan_Out_Policy",
        "enumeration (Broadcast, RoundRobin, Selective)",
    ),
    ("Queue_Size", "aadlinteger"),
    (
        "Queue_Processing_Protocol",
        "enumeration (FIFO, LIFO, Priority)",
    ),
    (
        "Overflow_Handling_Protocol",
        "enumeration (DropOldest, DropNewest, Error)",
    ),
    ("Transmission_Type", "enumeration (push, pull)"),
    ("Input_Rate", "Rate_Spec"),
    ("Output_Rate", "Rate_Spec"),
    ("Data_Rate", "aadlinteger units Data_Rate_Units"),
    (
        "Connection_Pattern",
        "list of list of Supported_Connection_Patterns",
    ),
    ("Connection_Set", "list of Connection_Pair"),
    ("Latency", "Time_Range"),
    ("Actual_Latency", "Time_Range"),
    ("Required_Connection", "list of reference (port)"),
];

// ── Memory_Properties ───────────────────────────────────────────────

const MEMORY_PROPERTIES: &[(&str, &str)] = &[
    ("Data_Size", "Size"),
    ("Code_Size", "Size"),
    ("Stack_Size", "Size"),
    ("Heap_Size", "Size"),
    ("Byte_Count", "aadlinteger"),
    ("Word_Size", "Size"),
    ("Word_Space", "aadlinteger 1..2**32"),
    ("Base_Address", "aadlinteger"),
    ("Source_Code_Size", "Size"),
    ("Source_Data_Size", "Size"),
    ("Source_Stack_Size", "Size"),
    ("Source_Heap_Size", "Size"),
    ("Runtime_Protection", "aadlboolean"),
    ("Read_Only", "aadlboolean"),
];

// ── Deployment_Properties ───────────────────────────────────────────

const DEPLOYMENT_PROPERTIES: &[(&str, &str)] = &[
    (
        "Allowed_Processor_Binding",
        "list of reference (processor, virtual processor, device, system)",
    ),
    (
        "Actual_Processor_Binding",
        "list of reference (processor, virtual processor)",
    ),
    (
        "Allowed_Memory_Binding",
        "list of reference (memory, system, processor)",
    ),
    (
        "Actual_Memory_Binding",
        "list of reference (memory, system, processor)",
    ),
    (
        "Allowed_Connection_Binding",
        "list of reference (bus, virtual bus, processor, virtual processor, device, memory, system)",
    ),
    (
        "Actual_Connection_Binding",
        "list of reference (bus, virtual bus, processor, virtual processor, device, memory, system)",
    ),
    (
        "Allowed_Dispatch_Protocol",
        "list of Supported_Dispatch_Protocols",
    ),
    ("Actual_Subprogram_Call", "reference (subprogram)"),
    ("Actual_Subprogram_Call_Binding", "list of reference"),
    ("Preemptive_Scheduler", "aadlboolean"),
    (
        "Scheduling_Protocol",
        "list of Supported_Scheduling_Protocols",
    ),
    (
        "Not_Collocated",
        "record (Targets: list of reference; Location: classifier)",
    ),
    ("Priority_Map", "list of Priority_Mapping"),
    ("Priority_Range", "range of aadlinteger"),
];

// ── Thread_Properties ───────────────────────────────────────────────

const THREAD_PROPERTIES: &[(&str, &str)] = &[
    (
        "Dispatch_Protocol",
        "enumeration (Periodic, Sporadic, Aperiodic, Timed, Hybrid, Background)",
    ),
    ("Dispatch_Trigger", "list of reference (port)"),
    ("Priority", "aadlinteger"),
    ("Criticality", "aadlinteger"),
    (
        "POSIX_Scheduling_Policy",
        "enumeration (SCHED_FIFO, SCHED_RR, SCHED_OTHERS)",
    ),
    (
        "Active_Thread_Handling_Protocol",
        "Supported_Active_Thread_Handling_Protocols",
    ),
    (
        "Active_Thread_Queue_Handling_Protocol",
        "enumeration (flush, hold)",
    ),
    // AS5506D §5.4.4: concurrency control protocol used for shared
    // resources accessed by this thread. `Priority_Inheritance_Protocol`
    // and `Priority_Ceiling_Protocol` enable PIP/PCP blocking analysis
    // in the v0.7.1 hierarchical RTA; `Stop_For_Lock` and `None` opt out.
    (
        "Locking_Protocol",
        "enumeration (Priority_Ceiling_Protocol, Priority_Inheritance_Protocol, Stop_For_Lock, None)",
    ),
];

// ── Programming_Properties ──────────────────────────────────────────

const PROGRAMMING_PROPERTIES: &[(&str, &str)] = &[
    ("Source_Language", "list of Supported_Source_Languages"),
    ("Source_Text", "list of aadlstring"),
    ("Source_Name", "aadlstring"),
    ("Type_Source_Name", "aadlstring"),
    ("Hardware_Description_Source_Text", "list of aadlstring"),
    (
        "Hardware_Source_Language",
        "Supported_Hardware_Source_Languages",
    ),
    ("Device_Driver", "classifier (abstract implementation)"),
    (
        "Initialize_Entrypoint",
        "classifier (subprogram classifier)",
    ),
    (
        "Initialize_Entrypoint_Call_Sequence",
        "classifier (subprogram classifier)",
    ),
    ("Initialize_Entrypoint_Source_Text", "aadlstring"),
    ("Compute_Entrypoint", "classifier (subprogram classifier)"),
    (
        "Compute_Entrypoint_Call_Sequence",
        "classifier (subprogram classifier)",
    ),
    ("Compute_Entrypoint_Source_Text", "aadlstring"),
    ("Activate_Entrypoint", "classifier (subprogram classifier)"),
    (
        "Activate_Entrypoint_Call_Sequence",
        "classifier (subprogram classifier)",
    ),
    ("Activate_Entrypoint_Source_Text", "aadlstring"),
    (
        "Deactivate_Entrypoint",
        "classifier (subprogram classifier)",
    ),
    (
        "Deactivate_Entrypoint_Call_Sequence",
        "classifier (subprogram classifier)",
    ),
    ("Deactivate_Entrypoint_Source_Text", "aadlstring"),
    ("Finalize_Entrypoint", "classifier (subprogram classifier)"),
    (
        "Finalize_Entrypoint_Call_Sequence",
        "classifier (subprogram classifier)",
    ),
    ("Finalize_Entrypoint_Source_Text", "aadlstring"),
    ("Recover_Entrypoint", "classifier (subprogram classifier)"),
    (
        "Recover_Entrypoint_Call_Sequence",
        "classifier (subprogram classifier)",
    ),
    ("Recover_Entrypoint_Source_Text", "aadlstring"),
];

// ── Modeling_Properties ─────────────────────────────────────────────

const MODELING_PROPERTIES: &[(&str, &str)] = &[
    (
        "Classifier_Matching_Rule",
        "enumeration (Classifier_Match, Equivalence, Subset, Conversion, Complement)",
    ),
    (
        "Classifier_Substitution_Rule",
        "enumeration (Classifier_Match, Type_Extension, Signature_Match)",
    ),
    (
        "Prototype_Substitution_Rule",
        "enumeration (Classifier_Match, Type_Extension, Signature_Match)",
    ),
    ("Implemented_As", "classifier (abstract implementation)"),
];

// ── AADL_Project ────────────────────────────────────────────────────

const AADL_PROJECT: &[(&str, &str)] = &[
    (
        "Supported_Dispatch_Protocols",
        "list of Supported_Dispatch_Protocols",
    ),
    (
        "Supported_Scheduling_Protocols",
        "list of Supported_Scheduling_Protocols",
    ),
    (
        "Supported_Source_Languages",
        "list of Supported_Source_Languages",
    ),
    (
        "Supported_Hardware_Source_Languages",
        "list of Supported_Hardware_Source_Languages",
    ),
    ("Max_Thread_Compute_Execution_Time", "Time"),
    ("Max_Urgency", "aadlinteger"),
    ("Max_Byte_Count", "aadlinteger"),
    ("Max_Word_Space", "aadlinteger"),
    ("Max_Memory_Size", "Size"),
    ("Max_Queue_Size", "aadlinteger"),
    ("Data_Volume", "aadlinteger units Data_Volume_Units"),
    (
        "Supported_Connection_Patterns",
        "enumeration (One_To_One, All_To_All, One_To_All, All_To_One, Next, Previous, Cyclic_Next, Cyclic_Previous)",
    ),
    (
        "Supported_Active_Thread_Handling_Protocols",
        "enumeration (abort, complete_one_flush_queue, complete_one_transfer_queue, complete_one_stop, complete_all, stop)",
    ),
];

// ── Spar_Timing ─────────────────────────────────────────────────────
//
// Non-standard property set defined by spar itself (not AS5506); used
// for IRQ-aware RTA (Track A, v0.7.0). Models the interrupt layer so
// hierarchical RTA can reason about ISR priority, the ISR body's own
// BCET..WCET, the hardware-dispatch latency bound, and the top-half /
// bottom-half deferred-work split.

const SPAR_TIMING: &[(&str, &str)] = &[
    // Priority at which the ISR executes (higher than any task).
    // Drives hierarchical RTA layer ordering. Applies to thread
    // (handler thread) and virtual processor (ISR layer).
    ("ISR_Priority", "aadlinteger"),
    // BCET..WCET of the ISR body itself, separately from the handler
    // thread. Applies to thread and device.
    ("ISR_Execution_Time", "Time_Range"),
    // Platform-given upper bound on IRQ-assertion → ISR-entry
    // (hardware + kernel dispatch). Drives the "from wire to handler"
    // latency chain. Applies to processor and device.
    ("Interrupt_Latency_Bound", "Time"),
    // Reference to the thread that handles deferred ISR work (classic
    // top-half / bottom-half split). Applies to thread and device.
    ("Bottom_Half_Server", "reference (thread)"),
    // User-supplied bound on how long a higher-priority task can be
    // blocked by lower-priority tasks holding shared resources, under
    // the configured Thread_Properties::Locking_Protocol (PIP/PCP).
    // Drives the B_i term in the v0.7.1 hierarchical RTA recurrence.
    // Applies to thread.
    ("Critical_Section_Blocking", "Time"),
];

// ── Spar_Trace ──────────────────────────────────────────────────────
//
// Non-standard property set defined by spar itself (not AS5506); used
// for closed-loop trace verification (v0.8.0 precursor). Annotates
// components whose entry/exit codegen should emit a runtime trace
// event and carries design-time predictions against which the observed
// traces are compared by `spar verify-trace`.

const SPAR_TRACE: &[(&str, &str)] = &[
    // Flags a component whose entry/exit codegen should emit a trace
    // event (Zephyr CTF k_*-primitive style in v0.8.0).
    ("Probe_Point", "aadlboolean"),
    // Design-time best-case prediction, separate from
    // Compute_Execution_Time because these are predictions for runtime
    // comparison, not the declared WCET the scheduler uses.
    ("Expected_BCET", "Time"),
    // Design-time worst-case prediction (runtime-comparison only).
    ("Expected_WCET", "Time"),
    // Design-time mean/expected prediction (runtime-comparison only).
    ("Expected_Mean", "Time"),
];

// ── Spar_Network ────────────────────────────────────────────────────
//
// Non-standard property set defined by spar itself (not AS5506); used
// for TSN/Ethernet WCTT analysis (Track D, v0.8.0). Provides the AADL
// vocabulary for switch modeling under the Option C decision in
// research PR #152: a switched bus is modeled as
// `bus implementation` carrying a `Switch_Type` discriminator.
//
// Phase 1 (this milestone) covers FIFO + Priority networks. Phase 2's
// TSN-specific properties land in a separate `Spar_TSN::*` set.
//
// See `docs/designs/track-d-tsn-wctt-research.md` §5.1.

const SPAR_NETWORK: &[(&str, &str)] = &[
    // Discriminator for the bus's forwarding discipline. `FIFO` and
    // `Priority` cover Phase 1 (classical Ethernet, CAN, FlexRay
    // priority-based). `TSN` is reserved for Phase 2's scheduled-traffic
    // service curves; analysis passes treat it as opaque until the
    // Spar_TSN property set lands.
    ("Switch_Type", "enumeration (FIFO, Priority, TSN)"),
    // Per-port queue capacity in frames. Bounds the burst that can
    // accumulate at a switch egress before drops; an input to the
    // backlog bound used by the WCTT analysis.
    ("Queue_Depth", "aadlinteger"),
    // Store-and-forward latency: per-hop best-case .. worst-case
    // contribution from switch fabric and MAC processing. Modeled as
    // Time_Range so analyses can preserve BCET..WCET separation.
    ("Forwarding_Latency", "Time_Range"),
    // Egress link bandwidth per port. Note: AADL's `Data_Rate` is a
    // unit-typed integer (`aadlinteger units Data_Rate_Units`) in
    // Communication_Properties; the type description here is the
    // human-readable form. Proper unit-aware parsing of `Data_Rate`
    // is deferred to the WCTT analysis pass (Track D commit 4).
    ("Output_Rate", "Data_Rate"),
    // Per-bus end-to-end WCTT budget. When set on a switched bus, the
    // Track D commit 4 `wctt.rs` analysis pass compares each predicted
    // per-stream end-to-end traversal-time bound against this budget
    // and emits a `WcttExceedsBudget` Error when the prediction
    // exceeds it. Modeled as Time so it lowers to picoseconds via the
    // existing AADL time-unit machinery.
    ("WCTT_Budget", "Time"),
];

// ── Spar_Migration ──────────────────────────────────────────────────
//
// Non-standard property set defined by spar itself (not AS5506); used
// for the v0.8.0 Track E "frozen-platform / mobile-application" split
// and the hypothetical-rebinding oracle. Provides the AADL vocabulary
// for declaring which items are platform (immutable for hypothetical
// rebinding) vs. which are application (eligible for movement). Per
// the design research in `docs/designs/track-e-migration-research.md`
// §6.1.

const SPAR_MIGRATION: &[(&str, &str)] = &[
    // Marks the item as platform — its binding/properties cannot be
    // altered by hypothetical-rebinding queries. Default false. Applies
    // to every component category (process, processor, memory, bus,
    // device, system, thread, …).
    ("Frozen", "aadlboolean"),
    // Marks the item as application — eligible for hypothetical
    // rebinding. Default false. Mutually inconsistent with Frozen=true;
    // when both are set Frozen wins (defensive; see is_frozen helper).
    ("Mobile", "aadlboolean"),
    // Enumerates the set of valid rebinding targets. Empty list = no
    // restriction beyond the platform's frozen set.
    //
    // TODO(v0.9.0): broaden to "list of reference (component)" once the
    // AADL type table supports the generic-component reference form.
    // Today we register as `list of reference (thread)` — the most
    // common case for hypothetical rebinding (threads are what get
    // rebound). Per §6.1 of the migration research; the property set
    // surface is permissive at the registration level since the
    // declarative type only gates parser-level type checking, and
    // analyses read the references untyped via PropertyExpr.
    ("Allowed_Targets", "list of reference (thread)"),
    // Human-readable reason for `Frozen => true`. For audit trails.
    ("Pinned_Reason", "aadlstring"),
];

// ── Spar_Power ──────────────────────────────────────────────────────
//
// Non-standard property set defined by spar itself (not AS5506); used
// by the v0.8.0 Track E commit 5/8 multi-objective enumeration ranker
// (`spar moves enumerate --objective total-power`). Sits alongside the
// existing `SEI::PowerBudget` / `Physical_Properties::Power_Budget`
// vocabulary read by `spar-analysis::weight_power` so users with neither
// of those upstream sets in scope can still annotate per-component
// power consumption for design-space ranking.
//
// Modeled as `Time` so the value lowers to picoseconds via the existing
// AADL time-unit machinery — semantically the value carries milliwatts
// and is read with [`crate::power::read_power_budget_mw`], but using
// `Time` for the declarative type lets us reuse the time-aware lowerer
// without inventing a new "Power" base type for v0.8.0. The `mw`
// suffix is documented in the helper, not enforced at the
// property-set level.

const SPAR_POWER: &[(&str, &str)] = &[
    // Per-component power-budget annotation in milliwatts. Read by the
    // multi-objective ranker so users can score candidate bindings on
    // total power. Optional — when absent the candidate's power
    // contribution to the score is zero.
    ("Power_Budget", "Time"),
];

// ── Spar_TSN ────────────────────────────────────────────────────────
//
// Non-standard property set defined by spar itself (not AS5506); used
// for Time-Sensitive Networking (TSN) WCTT analysis (Track D Phase 2,
// v0.8.1+). Provides the AADL vocabulary for TSN-shaped service
// curves: TAS gate-control schedules (802.1Qbv), CBS credit-pool
// classes (802.1Qav), and frame preemption (802.1Qbu). Sits alongside
// `Spar_Network::*` (Phase 1, switch-discriminator + classical
// FIFO/Priority disciplines).
//
// v0.8.1 commit 1 ships the property surface only; subsequent commits
// in the v0.8.1 series add the analysis math (TAS gate-window service
// curves, CBS credit accounting, frame-preemption hooks). See
// `docs/designs/track-d-tsn-wctt-research.md` §5.1 (property design)
// and §5.2 (switch modeling).

const SPAR_TSN: &[(&str, &str)] = &[
    // Per-stream identifier required by TAS gate-control lists and
    // by stream reservation (802.1Qcc). Applies to port and connection.
    ("Stream_ID", "aadlinteger 0..2**32-1"),
    // 802.1Q priority class (0-7). Drives queue selection at switches
    // and gate-mask matching in the TAS gate-control list.
    // Applies to port and connection.
    ("Class_of_Service", "aadlinteger 0..7"),
    // Time-aware-shaper gate schedule — 802.1Qbv gate-control list.
    // For v0.8.1 commit 1 the value is parsed only as an opaque string
    // blob (the structured form lands in v0.8.1 commit 2 once the TAS
    // service-curve math is wired up).
    //
    // Future v0.9.x: structured form via Gate_Window record.
    //
    // Applies to bus.
    ("Gate_Control_List", "aadlstring"),
    // Maximum frame size in bytes (typed as `aadlinteger units
    // Size_Units` so it lowers to bytes via the existing AADL
    // size-unit machinery). Frame-preemption (802.1Qbu) and
    // serialization-time terms read this. Applies to port and
    // connection.
    ("Max_Frame_Size", "aadlinteger units Size_Units"),
    // Whether frames in this class can be pre-empted by Express
    // traffic (802.1Qbu). Applies to port and connection.
    ("Frame_Preemption", "aadlboolean"),
    // Per-class reserved bandwidth (CBS idleSlope) for the 802.1Qav
    // Credit-Based Shaper. Expressed as `aadlinteger units
    // Data_Rate_Units` so it lowers via the same data-rate machinery
    // as `Spar_Network::Output_Rate`. The CBS analysis (v0.8.1
    // commit 3) uses this as the reserved bps for a class — the full
    // hi/lo credit slope arithmetic is computed inside the analysis.
    // Applies to bus and port.
    ("Bandwidth_Reservation", "aadlinteger units Data_Rate_Units"),
    // Per-hop gPTP (IEEE 802.1AS) synchronization-error budget ε. In
    // a real TSN deployment the gate-control list is enforced against
    // the local synchronized clock, which differs from the master
    // clock by at most ε per hop; v0.9.1 NC soundness pass subtracts
    // ε from the effective TAS open time and adds ε to the worst-case
    // gate latency so the bounds remain sound under realistic clock
    // accuracy. Default unset = 0 (legacy v0.8.1 behaviour).
    // Applies to bus and processor.
    ("Sync_Error", "aadlinteger units Time_Units"),
    // CBS hi-credit / lo-credit (802.1Qav §34.5). Real Qcc/YANG configs
    // (`ieee802-dot1q-bridge`, `tsn-stream`) carry these explicitly per
    // traffic class. v0.8.1 hardcoded both to `Spar_TSN::Max_Frame_Size`
    // (default 1518 bytes) which made the CBS recovery term
    // `loCredit / |sendSlope|` constant and load-bearing on the bound
    // for any tight AVB design. v0.9.2 adds explicit overrides; when
    // unset the v0.8.1 default is preserved (byte-identical).
    // Applies to port and connection.
    ("Hi_Credit", "aadlinteger units Size_Units"),
    ("Lo_Credit", "aadlinteger units Size_Units"),
];

// ── Spar_Identity ───────────────────────────────────────────────────
//
// Non-standard property set defined by spar itself (not AS5506); used
// for runtime/declared topology reconciliation (v0.10.0 trace-topology
// foundation, Track G). Provides the AADL vocabulary that lets spar
// match an OEM's runtime artefacts (PCAPNG captures, LLDP topology
// snapshots, Qcc YANG configs, gPTP logs) against the AADL declaration
// of "what should be on the wire" so the v0.11.0 reconciliation engine
// can emit the five deterministic checks
// (IdentityUnknown, TopologyMissingWiring, ConfigDrift,
//  GptpOutOfBudget, BinaryMismatch) and the v1.0 SARIF + signed
// in-toto attestation artefact.
//
// v0.10.0 ships the property surface only; the parsers and the
// reconciliation engine land in subsequent commits. See
// `docs/designs/v0.10.0-trace-topology.md` (the v1 design doc) and
// `docs/contracts/spar-trace-topology-v1.md` (the external-integrator
// contract).

const SPAR_IDENTITY: &[(&str, &str)] = &[
    // L2 MAC address of a device or processor — the canonical identity
    // a PCAPNG capture and LLDP snapshot will report. Applies to
    // device, processor.
    ("MAC_Address", "aadlstring"),
    // 802.1Q VLAN ID carried by frames on a connection or bus
    // (`0..4094` per 802.1Q-2022, with 0 meaning "priority-tagged, no
    // VLAN" and 4095 reserved). Applies to connection, bus.
    ("VLAN_ID", "aadlinteger 0 .. 4094"),
    // 802.1Qcc CB stream-handle for a reserved stream. The Qcc YANG
    // config declares the same handle; reconciliation matches against
    // this value. Applies to connection.
    ("Stream_Handle", "aadlinteger"),
    // L2 destination multicast group MAC — for multicast streams the
    // Qcc reservation declares the destination MAC; PCAPNG captures
    // observe it. Applies to connection.
    ("Multicast_Group", "aadlstring"),
    // LLDP chassis-id of a device, processor, or bus endpoint as
    // reported by the runtime LLDP topology snapshot (typically a MAC
    // or interface-name). Applies to device, processor, bus.
    ("LLDP_Chassis_Id", "aadlstring"),
    // LLDP port-id of a bus access feature as reported by the runtime
    // LLDP snapshot. Applies to bus access (feature-level).
    ("LLDP_Port_Id", "aadlstring"),
    // L3 IPv4 address of an addressable AADL component as reported by
    // runtime ARP / DHCP snapshots. Applies to device, processor,
    // system, bus, abstract.
    ("IPv4_Address", "aadlstring"),
    // L3 IPv6 address of an addressable AADL component as reported by
    // runtime NDP / DHCPv6 snapshots. Applies to device, processor,
    // system, bus, abstract.
    ("IPv6_Address", "aadlstring"),
];

// ── Spar_Handshake ──────────────────────────────────────────────────
//
// Non-standard property set defined by spar itself (not AS5506); the
// per-obligation timing check of spar#749 (b), after Safety Handshakes,
// arXiv 2612.27056, Eq. 3: an obligation may be held only if
//
//   Check_Period + Monitor_Latency + Decision_Time + Comms_Time
//     + Actuation_Time + Recovery_Time + Margin <= Time_To_Irrecoverable.
//
// On a component, all eight are declared and the sum is checked. On an
// end-to-end flow, the flow's computed worst-case latency stands for the
// first five terms, and the flow declares Recovery_Time, Margin and
// Time_To_Irrecoverable. Time_To_Irrecoverable marks the obligation.

const SPAR_HANDSHAKE: &[(&str, &str)] = &[
    // Period between monitor checks (Delta).
    ("Check_Period", "Time"),
    // Monitor latency (L).
    ("Monitor_Latency", "Time"),
    // Decision-making budget (T_dec).
    ("Decision_Time", "Time"),
    // Communication budget (T_comm).
    ("Comms_Time", "Time"),
    // Actuation budget (T_act).
    ("Actuation_Time", "Time"),
    // Recovery budget (T_rec).
    ("Recovery_Time", "Time"),
    // Reserved timing margin (delta), named so it is never folded into
    // another term by hand.
    ("Margin", "Time"),
    // Time from hazard onset to the point recovery is no longer
    // possible (T_irr). Its presence makes the holder an obligation.
    ("Time_To_Irrecoverable", "Time"),
];

// ── Wit ─────────────────────────────────────────────────────────────
//
// WIT-mapping properties for `spar codegen` (#709). relay's model declares a
// relay-local `property set Wit` with the same names (spar#709, relay#758);
// a model's own `Wit` set takes precedence over this one, so that file keeps
// working and can be deleted. Only the properties codegen reads are listed.

const WIT: &[(&str, &str)] = &[
    // The record field may be absent: WIT `option<T>`, Rust `Option<T>`.
    // Applies to a data subcomponent. #709 item 1e.
    ("Optional", "aadlboolean"),
    // The WIT field name when the AADL one cannot be used (an AADL reserved
    // word such as `mode`). Applies to a data subcomponent. #709 item 1f.
    ("Name", "aadlstring"),
];

/// Helper: collect properties from a table into the result vector.
fn collect_properties(
    table: &[(&'static str, &'static str)],
    property_set: &'static str,
    result: &mut Vec<StandardProperty>,
) {
    for &(name, ty) in table {
        result.push(StandardProperty {
            name,
            property_set,
            type_description: ty,
        });
    }
}

/// Return all standard properties across all predefined property sets.
pub fn all_standard_properties() -> Vec<StandardProperty> {
    let mut result = Vec::new();

    collect_properties(TIMING_PROPERTIES, "Timing_Properties", &mut result);
    collect_properties(
        COMMUNICATION_PROPERTIES,
        "Communication_Properties",
        &mut result,
    );
    collect_properties(MEMORY_PROPERTIES, "Memory_Properties", &mut result);
    collect_properties(DEPLOYMENT_PROPERTIES, "Deployment_Properties", &mut result);
    collect_properties(THREAD_PROPERTIES, "Thread_Properties", &mut result);
    collect_properties(
        PROGRAMMING_PROPERTIES,
        "Programming_Properties",
        &mut result,
    );
    collect_properties(MODELING_PROPERTIES, "Modeling_Properties", &mut result);
    collect_properties(AADL_PROJECT, "AADL_Project", &mut result);
    collect_properties(SPAR_TIMING, "Spar_Timing", &mut result);
    collect_properties(SPAR_TRACE, "Spar_Trace", &mut result);
    collect_properties(SPAR_NETWORK, "Spar_Network", &mut result);
    collect_properties(SPAR_MIGRATION, "Spar_Migration", &mut result);
    collect_properties(SPAR_POWER, "Spar_Power", &mut result);
    collect_properties(SPAR_TSN, "Spar_TSN", &mut result);
    collect_properties(SPAR_IDENTITY, "Spar_Identity", &mut result);
    collect_properties(SPAR_HANDSHAKE, "Spar_Handshake", &mut result);
    collect_properties(WIT, "Wit", &mut result);

    result
}

/// Check if a property set name is a standard predefined set.
///
/// Comparison is case-insensitive per the AADL spec.
pub fn is_standard_property_set(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    STANDARD_PROPERTY_SET_NAMES
        .iter()
        .any(|s| s.to_ascii_lowercase() == lower)
}

/// Map a lowercased property set name to its table of properties.
fn lookup_table(set_lower: &str) -> Option<&'static [(&'static str, &'static str)]> {
    match set_lower {
        "timing_properties" => Some(TIMING_PROPERTIES),
        "communication_properties" => Some(COMMUNICATION_PROPERTIES),
        "memory_properties" => Some(MEMORY_PROPERTIES),
        "deployment_properties" => Some(DEPLOYMENT_PROPERTIES),
        "thread_properties" => Some(THREAD_PROPERTIES),
        "programming_properties" => Some(PROGRAMMING_PROPERTIES),
        "modeling_properties" => Some(MODELING_PROPERTIES),
        "aadl_project" => Some(AADL_PROJECT),
        "spar_timing" => Some(SPAR_TIMING),
        "spar_trace" => Some(SPAR_TRACE),
        "spar_network" => Some(SPAR_NETWORK),
        "spar_migration" => Some(SPAR_MIGRATION),
        "spar_power" => Some(SPAR_POWER),
        "spar_tsn" => Some(SPAR_TSN),
        "spar_identity" => Some(SPAR_IDENTITY),
        "spar_handshake" => Some(SPAR_HANDSHAKE),
        "wit" => Some(WIT),
        _ => None,
    }
}

/// Get all property names in a standard property set.
///
/// Returns an empty vec if `set_name` is not a standard set.
/// Comparison is case-insensitive.
pub fn standard_properties_in_set(set_name: &str) -> Vec<&'static str> {
    let lower = set_name.to_ascii_lowercase();
    match lookup_table(&lower) {
        Some(table) => table.iter().map(|&(name, _)| name).collect(),
        None => Vec::new(),
    }
}

/// Get the type description for a specific standard property.
///
/// Returns `None` if the property set or property name is not found.
/// Comparison is case-insensitive.
pub fn standard_property_type(set_name: &str, property_name: &str) -> Option<&'static str> {
    let set_lower = set_name.to_ascii_lowercase();
    let prop_lower = property_name.to_ascii_lowercase();

    lookup_table(&set_lower)?
        .iter()
        .find(|&&(name, _)| name.to_ascii_lowercase() == prop_lower)
        .map(|&(_, ty)| ty)
}

/// The declarations `set::name` may mean: the one in that set, or, where the
/// name needs no set, one in each set that has the name.
pub fn property_declarations(set: &str, name: &str) -> Vec<StandardProperty> {
    type ByName = std::collections::HashMap<String, Vec<StandardProperty>>;
    static BY_NAME: std::sync::OnceLock<ByName> = std::sync::OnceLock::new();
    let by_name = BY_NAME.get_or_init(|| {
        let mut by_name = ByName::new();
        for p in all_standard_properties() {
            by_name
                .entry(p.name.to_ascii_lowercase())
                .or_default()
                .push(p);
        }
        by_name
    });
    let Some(found) = by_name.get(&name.to_ascii_lowercase()) else {
        return Vec::new();
    };
    let own = (found.iter()).find(|p| p.property_set.eq_ignore_ascii_case(set));
    match own {
        Some(own) => vec![own.clone()],
        None if set.is_empty() || is_named_without_set(set, name) => found.clone(),
        None => Vec::new(),
    }
}

/// The type of `set::name`, if all its declarations have the same.
pub(crate) fn declared_type(set: &str, name: &str) -> Option<&'static str> {
    let found = property_declarations(set, name);
    let ty = found.first()?.type_description;
    found.iter().all(|p| p.type_description == ty).then_some(ty)
}

/// The sets AS5506 predeclares. Their properties may be named without the set.
const PREDECLARED_SETS: &[&str] = &[
    "Timing_Properties",
    "Communication_Properties",
    "Memory_Properties",
    "Deployment_Properties",
    "Thread_Properties",
    "Programming_Properties",
    "Modeling_Properties",
    "AADL_Project",
];

/// Further sets whose properties spar also reads without the set. spar has no
/// table for the two annex sets.
const ANNEX_SETS: &[&str] = &["ARINC653", "Data_Model"];

/// Whether `set::name` and a bare `name` are the same property.
///
/// They are for each property of a predeclared set, and for those of the sets
/// spar defines and of two annexes, which spar reads by either name. A name
/// that two of these have, such as `Output_Rate`, is ambiguous without its set,
/// and a user's `My_Set::Period` is not `Period`: neither is the same.
pub fn is_named_without_set(set: &str, name: &str) -> bool {
    let is_in = |sets: &[&str]| sets.iter().any(|s| s.eq_ignore_ascii_case(set));
    let predeclared = is_in(PREDECLARED_SETS);
    if !predeclared && !is_in(ANNEX_SETS) && !is_in(STANDARD_PROPERTY_SET_NAMES) {
        return false;
    }
    let owners = owners_of(name);
    match owners {
        // Not every property of a predeclared set or an annex is in a table.
        [] => true,
        // All predeclared sets are one name space.
        [one] => one.eq_ignore_ascii_case(set) || (predeclared && PREDECLARED_SETS.contains(one)),
        _ => false,
    }
}

/// The sets that have a property `name`, with one entry for all predeclared.
fn owners_of(name: &str) -> &'static [&'static str] {
    type Owners = std::collections::HashMap<String, Vec<&'static str>>;
    static OWNERS: std::sync::OnceLock<Owners> = std::sync::OnceLock::new();
    let owners = OWNERS.get_or_init(|| {
        let mut owners = Owners::new();
        let listed = all_standard_properties().into_iter();
        let listed = listed.map(|p| (p.property_set, p.name));
        for (set, name) in listed.chain(INHERIT_PROPERTIES.iter().map(|p| (p.property_set, p.name)))
        {
            let sets = owners.entry(name.to_ascii_lowercase()).or_default();
            let known = |s: &&str| {
                *s == set || (PREDECLARED_SETS.contains(s) && PREDECLARED_SETS.contains(&set))
            };
            if !sets.iter().any(known) {
                sets.push(set);
            }
        }
        owners
    });
    let found = owners.get(&name.to_ascii_lowercase());
    found.map_or(&[], Vec::as_slice)
}

// ── `inherit` properties (REQ-AADL-PROPERTY-INHERIT-001) ─────────────
//
// A property declared `inherit` takes its value from the CONTAINING
// component instance when the instance itself has none. This table is the
// set of `inherit` properties in the eight predeclared property sets, taken
// from the `inherit` keyword in OSATE's copies of them:
//
//   osate2 @ 87468992ee0d4c4cc856a72bd542899953f088f3,
//   core/org.osate.aadl2.contrib/resources/properties/Predeclared_Property_Sets/
//
// Only names, the `applies to` categories that can hold a COMPONENT
// instance, and line numbers are recorded here; no file text is copied.
// Deployment 15, Timing 8, Thread 5, Programming 3, Modeling 3 = 34;
// AADL_Project, Communication_Properties and Memory_Properties declare none.
//
// The `applies to` list matters: OSATE caches a value only on an instance
// that `acceptsProperty` (CachePropertyAssociationsSwitch.
// cachePropertyAssociations), and ComponentInstanceImpl.acceptsProperty
// accepts every property on an `abstract` component and otherwise matches
// the component's category. So a system's `Actual_Processor_Binding` reaches
// its threads and processes but not its processors or memories.

use crate::item_tree::ComponentCategory;

/// Which component instances may receive an inherited value of a property.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InheritReceivers {
    /// Components of these categories (plus `abstract`, which accepts all).
    Categories(&'static [ComponentCategory]),
    /// Every component instance: the property applies to `classifier` or
    /// `subcomponent`, and every component instance has one or the other.
    AnyComponent,
    /// Component instances whose classifier is an implementation
    /// (`applies to (component implementation)`).
    Implementations,
}

/// A predeclared property declared `inherit`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InheritProperty {
    /// The predeclared property set that defines it.
    pub property_set: &'static str,
    /// The property name.
    pub name: &'static str,
    /// The component instances that accept it.
    pub receivers: InheritReceivers,
}

impl InheritProperty {
    /// Whether a component instance of `category` accepts this property.
    /// `is_implementation` says whether its classifier is an implementation.
    pub fn accepts(&self, category: ComponentCategory, is_implementation: bool) -> bool {
        if category == ComponentCategory::Abstract {
            return true;
        }
        match self.receivers {
            InheritReceivers::Categories(cats) => cats.contains(&category),
            InheritReceivers::AnyComponent => true,
            InheritReceivers::Implementations => is_implementation,
        }
    }
}

const fn inh(
    property_set: &'static str,
    name: &'static str,
    receivers: InheritReceivers,
) -> InheritProperty {
    InheritProperty {
        property_set,
        name,
        receivers,
    }
}

mod cats {
    use crate::item_tree::ComponentCategory;
    use crate::item_tree::ComponentCategory::*;

    pub const PROC_BINDING: &[ComponentCategory] = &[
        Thread,
        ThreadGroup,
        Process,
        System,
        VirtualProcessor,
        Device,
    ];
    pub const MEM_BINDING_CLASS: &[ComponentCategory] = &[
        Thread,
        ThreadGroup,
        Process,
        System,
        Device,
        Data,
        Subprogram,
        SubprogramGroup,
        Processor,
        VirtualProcessor,
    ];
    pub const MEM_BINDING: &[ComponentCategory] = &[
        Memory,
        Thread,
        ThreadGroup,
        Process,
        System,
        Device,
        Data,
        Subprogram,
        SubprogramGroup,
        Processor,
        VirtualProcessor,
    ];
    pub const CONN_BINDING: &[ComponentCategory] =
        &[Thread, ThreadGroup, Process, System, VirtualBus];
    pub const FUNCTION_BINDING: &[ComponentCategory] =
        &[Subprogram, Thread, ThreadGroup, Process, System, Abstract];
    pub const PROVIDED_VB: &[ComponentCategory] = &[
        Bus,
        VirtualBus,
        Processor,
        VirtualProcessor,
        Device,
        Memory,
        System,
    ];
    pub const REQUIRED_VB: &[ComponentCategory] =
        &[VirtualBus, Thread, ThreadGroup, Process, System, Device];
    pub const SCHEDULING_PROTOCOL: &[ComponentCategory] = &[VirtualProcessor, Processor, System];
    pub const SOURCE_LANGUAGE: &[ComponentCategory] = &[
        Subprogram,
        Data,
        Thread,
        ThreadGroup,
        Process,
        System,
        Bus,
        Device,
        Processor,
        VirtualProcessor,
        VirtualBus,
    ];
    pub const SOURCE_TEXT: &[ComponentCategory] = &[
        Data,
        Subprogram,
        Thread,
        ThreadGroup,
        Process,
        System,
        VirtualBus,
        VirtualProcessor,
        Memory,
        Bus,
        Device,
        Processor,
    ];
    pub const HW_SOURCE_TEXT: &[ComponentCategory] = &[Memory, Bus, Device, Processor, System];
    pub const PRIORITY: &[ComponentCategory] =
        &[Thread, ThreadGroup, Process, System, Device, Data];
    pub const THREAD_TO_SYSTEM: &[ComponentCategory] = &[Thread, ThreadGroup, Process, System];
    pub const RUNTIME_PROTECTION: &[ComponentCategory] = &[Process, System, VirtualProcessor];
    pub const DEADLINE: &[ComponentCategory] = &[
        Thread,
        ThreadGroup,
        Process,
        System,
        Device,
        VirtualProcessor,
    ];
    pub const THREAD_AND_GROUP: &[ComponentCategory] = &[Thread, ThreadGroup];
    pub const THREAD: &[ComponentCategory] = &[Thread];
    pub const PERIOD: &[ComponentCategory] = &[
        Thread,
        ThreadGroup,
        Process,
        System,
        Device,
        VirtualProcessor,
        VirtualBus,
        Bus,
    ];
    pub const REFERENCE_TIME: &[ComponentCategory] = &[
        Device,
        Processor,
        Bus,
        System,
        Memory,
        VirtualBus,
        VirtualProcessor,
    ];
    pub const REFERENCE_PROCESSOR: &[ComponentCategory] = &[
        Subprogram,
        SubprogramGroup,
        Thread,
        ThreadGroup,
        Process,
        Device,
        System,
    ];
    pub const PROCESSOR: &[ComponentCategory] = &[Processor];
}

use InheritReceivers::{AnyComponent, Categories, Implementations};

/// Every `inherit` property of the predeclared property sets, with the
/// declaring line in osate2 @ 87468992 (see the block comment above).
pub const INHERIT_PROPERTIES: &[InheritProperty] = &[
    // Deployment_Properties.aadl
    inh(
        "Deployment_Properties",
        "Allowed_Processor_Binding_Class",
        Categories(cats::PROC_BINDING),
    ), // :13
    inh(
        "Deployment_Properties",
        "Allowed_Processor_Binding",
        Categories(cats::PROC_BINDING),
    ), // :29
    inh(
        "Deployment_Properties",
        "Actual_Processor_Binding",
        Categories(cats::PROC_BINDING),
    ), // :41
    inh(
        "Deployment_Properties",
        "Allowed_Memory_Binding_Class",
        Categories(cats::MEM_BINDING_CLASS),
    ), // :51
    inh(
        "Deployment_Properties",
        "Allowed_Memory_Binding",
        Categories(cats::MEM_BINDING),
    ), // :65
    inh(
        "Deployment_Properties",
        "Actual_Memory_Binding",
        Categories(cats::MEM_BINDING),
    ), // :72
    inh(
        "Deployment_Properties",
        "Allowed_Connection_Binding_Class",
        Categories(cats::CONN_BINDING),
    ), // :81
    inh(
        "Deployment_Properties",
        "Allowed_Connection_Binding",
        Categories(cats::CONN_BINDING),
    ), // :90
    inh(
        "Deployment_Properties",
        "Actual_Connection_Binding",
        Categories(cats::CONN_BINDING),
    ), // :96
    inh(
        "Deployment_Properties",
        "Actual_Function_Binding",
        Categories(cats::FUNCTION_BINDING),
    ), // :100
    inh(
        "Deployment_Properties",
        "Provided_Virtual_Bus_Class",
        Categories(cats::PROVIDED_VB),
    ), // :132
    inh(
        "Deployment_Properties",
        "Required_Virtual_Bus_Class",
        Categories(cats::REQUIRED_VB),
    ), // :139
    inh(
        "Deployment_Properties",
        "Provided_Connection_Quality_Of_Service",
        Categories(cats::PROVIDED_VB),
    ), // :144
    inh(
        "Deployment_Properties",
        "Required_Connection_Quality_Of_Service",
        Categories(cats::REQUIRED_VB),
    ), // :149
    inh(
        "Deployment_Properties",
        "Scheduling_Protocol",
        Categories(cats::SCHEDULING_PROTOCOL),
    ), // :215
    // Modeling_Properties.aadl
    inh(
        "Modeling_Properties",
        "Classifier_Matching_Rule",
        Implementations,
    ), // :14 (connection, component implementation)
    inh(
        "Modeling_Properties",
        "Classifier_Substitution_Rule",
        AnyComponent,
    ), // :19 (classifier, subcomponent, feature)
    inh(
        "Modeling_Properties",
        "Prototype_Substitution_Rule",
        AnyComponent,
    ), // :30 (prototype, classifier)
    // Programming_Properties.aadl
    inh(
        "Programming_Properties",
        "Source_Language",
        Categories(cats::SOURCE_LANGUAGE),
    ), // :178
    inh(
        "Programming_Properties",
        "Source_Text",
        Categories(cats::SOURCE_TEXT),
    ), // :197
    inh(
        "Programming_Properties",
        "Hardware_Description_Source_Text",
        Categories(cats::HW_SOURCE_TEXT),
    ), // :221
    // Thread_Properties.aadl
    inh("Thread_Properties", "Priority", Categories(cats::PRIORITY)), // :47
    inh(
        "Thread_Properties",
        "Active_Thread_Handling_Protocol",
        Categories(cats::THREAD_TO_SYSTEM),
    ), // :104
    inh(
        "Thread_Properties",
        "Active_Thread_Queue_Handling_Protocol",
        Categories(cats::THREAD_TO_SYSTEM),
    ), // :111
    inh(
        "Thread_Properties",
        "Runtime_Protection",
        Categories(cats::RUNTIME_PROTECTION),
    ), // :123
    inh(
        "Thread_Properties",
        "Synchronized_Component",
        Categories(cats::THREAD_TO_SYSTEM),
    ), // :134
    // Timing_Properties.aadl
    inh("Timing_Properties", "Deadline", Categories(cats::DEADLINE)), // :89
    inh(
        "Timing_Properties",
        "First_Dispatch_Time",
        Categories(cats::THREAD_AND_GROUP),
    ), // :94
    inh(
        "Timing_Properties",
        "Dispatch_Jitter",
        Categories(cats::THREAD_AND_GROUP),
    ), // :103
    inh(
        "Timing_Properties",
        "Dispatch_Offset",
        Categories(cats::THREAD),
    ), // :110
    inh("Timing_Properties", "Period", Categories(cats::PERIOD)),     // :190
    inh(
        "Timing_Properties",
        "Reference_Time",
        Categories(cats::REFERENCE_TIME),
    ), // :218
    inh(
        "Timing_Properties",
        "Reference_Processor",
        Categories(cats::REFERENCE_PROCESSOR),
    ), // :270
    inh(
        "Timing_Properties",
        "Scheduler_Quantum",
        Categories(cats::PROCESSOR),
    ), // :278
];

/// The `inherit` declaration for the property stored under the key
/// `(set, name)` of a [`PropertyMap`](crate::properties::PropertyMap), if
/// that property is `inherit`.
///
/// `set` is the qualifier as written, or `""` for an unqualified reference.
/// An unqualified name denotes the predeclared property of that name; a
/// qualified one is `inherit` only when the qualifier is the predeclared set
/// that defines it — a user's `My_Set::Period` is a different property.
/// Comparison is case-insensitive.
pub fn inherit_property(set: &str, name: &str) -> Option<&'static InheritProperty> {
    INHERIT_PROPERTIES.iter().find(|p| {
        p.name.eq_ignore_ascii_case(name)
            && (set.is_empty() || p.property_set.eq_ignore_ascii_case(set))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // rivet: verifies REQ-AADL-PROPERTY-ONE-NAME-001
    #[test]
    fn which_properties_need_no_set() {
        for (set, name) in [
            ("Timing_Properties", "Period"),
            ("timing_properties", "PERIOD"),
            ("Memory_Properties", "Base_Address"),
            ("Deployment_Properties", "Actual_Memory_Binding"),
            // Two predeclared sets have it in spar's tables.
            ("Memory_Properties", "Runtime_Protection"),
            ("Thread_Properties", "Runtime_Protection"),
            // Not in spar's tables.
            ("Memory_Properties", "Not_Listed"),
            ("ARINC653", "Module_Major_Frame"),
            ("Data_Model", "Data_Representation"),
            ("Spar_Timing", "Interrupt_Latency_Bound"),
        ] {
            assert!(is_named_without_set(set, name), "{set}::{name}");
        }
        for (set, name) in [
            ("My_Set", "Period"),
            ("My_Set", "Mine"),
            ("ARINC653", "Period"),
            ("Spar_Timing", "Period"),
            ("Communication_Properties", "Output_Rate"),
            ("Spar_Network", "Output_Rate"),
        ] {
            assert!(!is_named_without_set(set, name), "{set}::{name}");
        }
    }

    #[test]
    fn a_name_means_the_declarations_its_set_allows() {
        let sets = |set, name| -> Vec<_> {
            let found = property_declarations(set, name).into_iter();
            found.map(|p| p.property_set).collect()
        };
        assert_eq!(sets("Timing_Properties", "Period"), ["Timing_Properties"]);
        assert_eq!(sets("", "period"), ["Timing_Properties"]);
        // Another predeclared set is the same name space, a user's set is not.
        assert_eq!(sets("Thread_Properties", "Period"), ["Timing_Properties"]);
        assert_eq!(sets("My_Set", "Period"), [""; 0]);
        assert_eq!(sets("", "Not_Listed"), [""; 0]);
        // Two sets have it, with different types.
        let both = ["Communication_Properties", "Spar_Network"];
        assert_eq!(sets("", "Output_Rate"), both);
        assert_eq!(declared_type("", "Output_Rate"), None);
        assert_eq!(
            declared_type("Spar_Network", "Output_Rate"),
            Some("Data_Rate")
        );
        assert_eq!(declared_type("", "Period"), Some("Time"));
    }

    // rivet: verifies REQ-AADL-PROPERTY-INHERIT-001
    #[test]
    fn inherit_table_matches_the_predeclared_sets() {
        // Counts measured from the `inherit` keyword in osate2 @ 87468992's
        // predeclared property sets.
        let count = |set: &str| {
            INHERIT_PROPERTIES
                .iter()
                .filter(|p| p.property_set == set)
                .count()
        };
        assert_eq!(INHERIT_PROPERTIES.len(), 34);
        assert_eq!(count("Deployment_Properties"), 15);
        assert_eq!(count("Timing_Properties"), 8);
        assert_eq!(count("Thread_Properties"), 5);
        assert_eq!(count("Programming_Properties"), 3);
        assert_eq!(count("Modeling_Properties"), 3);

        // Keyed lookup: bare and matching-qualified names are inherit; a
        // non-inherit predeclared property and a user set's namesake are not.
        assert!(inherit_property("", "period").is_some());
        assert!(inherit_property("Timing_Properties", "Period").is_some());
        assert!(inherit_property("My_Set", "Period").is_none());
        assert!(inherit_property("", "Compute_Execution_Time").is_none());
        assert!(inherit_property("Deployment_Properties", "Actual_Processor_Binding").is_some());
        assert!(inherit_property("Timing_Properties", "Actual_Processor_Binding").is_none());

        // Receivers: a binding reaches a thread, not a processor; abstract
        // accepts every property.
        let apb = inherit_property("", "Actual_Processor_Binding").unwrap();
        assert!(apb.accepts(ComponentCategory::Thread, false));
        assert!(!apb.accepts(ComponentCategory::Processor, false));
        assert!(!apb.accepts(ComponentCategory::Memory, true));
        assert!(apb.accepts(ComponentCategory::Abstract, false));
        let cmr = inherit_property("", "Classifier_Matching_Rule").unwrap();
        assert!(cmr.accepts(ComponentCategory::Process, true));
        assert!(!cmr.accepts(ComponentCategory::Process, false));
        let csr = inherit_property("", "Classifier_Substitution_Rule").unwrap();
        assert!(csr.accepts(ComponentCategory::Memory, false));
    }

    #[test]
    fn test_is_standard_property_set() {
        assert!(is_standard_property_set("Timing_Properties"));
        assert!(is_standard_property_set("Communication_Properties"));
        assert!(is_standard_property_set("Memory_Properties"));
        assert!(is_standard_property_set("Deployment_Properties"));
        assert!(is_standard_property_set("Thread_Properties"));
        assert!(is_standard_property_set("Programming_Properties"));
        assert!(is_standard_property_set("Modeling_Properties"));
        assert!(is_standard_property_set("AADL_Project"));
        assert!(is_standard_property_set("Spar_Timing"));
        assert!(is_standard_property_set("Spar_Trace"));
        assert!(is_standard_property_set("Spar_Network"));
        assert!(is_standard_property_set("Spar_Migration"));
        assert!(is_standard_property_set("Spar_Power"));
        assert!(is_standard_property_set("Spar_TSN"));
        assert!(is_standard_property_set("Spar_Identity"));

        // Case-insensitive
        assert!(is_standard_property_set("timing_properties"));
        assert!(is_standard_property_set("TIMING_PROPERTIES"));
        assert!(is_standard_property_set("Timing_PROPERTIES"));
        assert!(is_standard_property_set("aadl_project"));
        assert!(is_standard_property_set("AADL_PROJECT"));

        // Not standard
        assert!(!is_standard_property_set("Custom_Properties"));
        assert!(!is_standard_property_set(""));
        assert!(!is_standard_property_set("Timing"));
    }

    #[test]
    fn test_standard_properties_in_timing() {
        let props = standard_properties_in_set("Timing_Properties");
        assert_eq!(props.len(), 12);
        assert!(props.contains(&"Period"));
        assert!(props.contains(&"Deadline"));
        assert!(props.contains(&"Compute_Execution_Time"));
        assert!(props.contains(&"Clock_Period"));
        assert!(props.contains(&"Reference_Time"));
        assert!(props.contains(&"Startup_Execution_Time"));
        assert!(props.contains(&"Clock_Jitter"));
        assert!(props.contains(&"First_Dispatch_Time"));
        assert!(props.contains(&"Dispatch_Jitter"));
        assert!(props.contains(&"Dispatch_Offset"));
        assert!(props.contains(&"Execution_Time"));
        assert!(props.contains(&"Process_Swap_Execution_Time"));
    }

    #[test]
    fn test_standard_properties_in_communication() {
        let props = standard_properties_in_set("Communication_Properties");
        assert_eq!(props.len(), 13);
        assert!(props.contains(&"Fan_Out_Policy"));
        assert!(props.contains(&"Queue_Size"));
        assert!(props.contains(&"Queue_Processing_Protocol"));
        assert!(props.contains(&"Overflow_Handling_Protocol"));
        assert!(props.contains(&"Transmission_Type"));
        assert!(props.contains(&"Input_Rate"));
        assert!(props.contains(&"Output_Rate"));
        assert!(props.contains(&"Data_Rate"));
        assert!(props.contains(&"Connection_Pattern"));
        assert!(props.contains(&"Connection_Set"));
        assert!(props.contains(&"Latency"));
        assert!(props.contains(&"Actual_Latency"));
        assert!(props.contains(&"Required_Connection"));
    }

    #[test]
    fn test_standard_properties_in_memory() {
        let props = standard_properties_in_set("Memory_Properties");
        assert_eq!(props.len(), 14);
        assert!(props.contains(&"Data_Size"));
        assert!(props.contains(&"Code_Size"));
        assert!(props.contains(&"Stack_Size"));
        assert!(props.contains(&"Heap_Size"));
        assert!(props.contains(&"Byte_Count"));
        assert!(props.contains(&"Word_Size"));
        assert!(props.contains(&"Word_Space"));
        assert!(props.contains(&"Base_Address"));
        assert!(props.contains(&"Source_Code_Size"));
        assert!(props.contains(&"Source_Data_Size"));
        assert!(props.contains(&"Source_Stack_Size"));
        assert!(props.contains(&"Source_Heap_Size"));
        assert!(props.contains(&"Runtime_Protection"));
        assert!(props.contains(&"Read_Only"));
    }

    #[test]
    fn test_standard_properties_in_deployment() {
        let props = standard_properties_in_set("Deployment_Properties");
        assert_eq!(props.len(), 14);
        assert!(props.contains(&"Allowed_Processor_Binding"));
        assert!(props.contains(&"Actual_Processor_Binding"));
        assert!(props.contains(&"Allowed_Memory_Binding"));
        assert!(props.contains(&"Actual_Memory_Binding"));
        assert!(props.contains(&"Allowed_Connection_Binding"));
        assert!(props.contains(&"Actual_Connection_Binding"));
        assert!(props.contains(&"Allowed_Dispatch_Protocol"));
        assert!(props.contains(&"Actual_Subprogram_Call"));
        assert!(props.contains(&"Actual_Subprogram_Call_Binding"));
        assert!(props.contains(&"Preemptive_Scheduler"));
        assert!(props.contains(&"Scheduling_Protocol"));
        assert!(props.contains(&"Not_Collocated"));
        assert!(props.contains(&"Priority_Map"));
        assert!(props.contains(&"Priority_Range"));
    }

    #[test]
    fn test_standard_properties_in_thread() {
        let props = standard_properties_in_set("Thread_Properties");
        assert_eq!(props.len(), 8);
        assert!(props.contains(&"Dispatch_Protocol"));
        assert!(props.contains(&"Dispatch_Trigger"));
        assert!(props.contains(&"Priority"));
        assert!(props.contains(&"Criticality"));
        assert!(props.contains(&"POSIX_Scheduling_Policy"));
        assert!(props.contains(&"Active_Thread_Handling_Protocol"));
        assert!(props.contains(&"Active_Thread_Queue_Handling_Protocol"));
        assert!(props.contains(&"Locking_Protocol"));
    }

    #[test]
    fn test_standard_properties_in_programming() {
        let props = standard_properties_in_set("Programming_Properties");
        assert_eq!(props.len(), 25);
        assert!(props.contains(&"Source_Language"));
        assert!(props.contains(&"Source_Text"));
        assert!(props.contains(&"Source_Name"));
        assert!(props.contains(&"Type_Source_Name"));
        assert!(props.contains(&"Hardware_Description_Source_Text"));
        assert!(props.contains(&"Hardware_Source_Language"));
        assert!(props.contains(&"Device_Driver"));
        assert!(props.contains(&"Initialize_Entrypoint"));
        assert!(props.contains(&"Initialize_Entrypoint_Call_Sequence"));
        assert!(props.contains(&"Initialize_Entrypoint_Source_Text"));
        assert!(props.contains(&"Compute_Entrypoint"));
        assert!(props.contains(&"Compute_Entrypoint_Call_Sequence"));
        assert!(props.contains(&"Compute_Entrypoint_Source_Text"));
        assert!(props.contains(&"Activate_Entrypoint"));
        assert!(props.contains(&"Activate_Entrypoint_Call_Sequence"));
        assert!(props.contains(&"Activate_Entrypoint_Source_Text"));
        assert!(props.contains(&"Deactivate_Entrypoint"));
        assert!(props.contains(&"Deactivate_Entrypoint_Call_Sequence"));
        assert!(props.contains(&"Deactivate_Entrypoint_Source_Text"));
        assert!(props.contains(&"Finalize_Entrypoint"));
        assert!(props.contains(&"Finalize_Entrypoint_Call_Sequence"));
        assert!(props.contains(&"Finalize_Entrypoint_Source_Text"));
        assert!(props.contains(&"Recover_Entrypoint"));
        assert!(props.contains(&"Recover_Entrypoint_Call_Sequence"));
        assert!(props.contains(&"Recover_Entrypoint_Source_Text"));
    }

    #[test]
    fn test_standard_properties_in_modeling() {
        let props = standard_properties_in_set("Modeling_Properties");
        assert_eq!(props.len(), 4);
        assert!(props.contains(&"Classifier_Matching_Rule"));
        assert!(props.contains(&"Classifier_Substitution_Rule"));
        assert!(props.contains(&"Prototype_Substitution_Rule"));
        assert!(props.contains(&"Implemented_As"));
    }

    #[test]
    fn test_standard_properties_in_aadl_project() {
        let props = standard_properties_in_set("AADL_Project");
        assert_eq!(props.len(), 13);
        assert!(props.contains(&"Supported_Dispatch_Protocols"));
        assert!(props.contains(&"Supported_Scheduling_Protocols"));
        assert!(props.contains(&"Supported_Source_Languages"));
        assert!(props.contains(&"Supported_Hardware_Source_Languages"));
        assert!(props.contains(&"Max_Thread_Compute_Execution_Time"));
        assert!(props.contains(&"Max_Urgency"));
        assert!(props.contains(&"Max_Byte_Count"));
        assert!(props.contains(&"Max_Word_Space"));
        assert!(props.contains(&"Max_Memory_Size"));
        assert!(props.contains(&"Max_Queue_Size"));
        assert!(props.contains(&"Data_Volume"));
        assert!(props.contains(&"Supported_Connection_Patterns"));
        assert!(props.contains(&"Supported_Active_Thread_Handling_Protocols"));
    }

    #[test]
    fn test_standard_properties_in_spar_timing() {
        // Spar_Timing is a known property set.
        assert!(is_standard_property_set("Spar_Timing"));

        let props = standard_properties_in_set("Spar_Timing");
        assert_eq!(props.len(), 5);
        assert!(props.contains(&"ISR_Priority"));
        assert!(props.contains(&"ISR_Execution_Time"));
        assert!(props.contains(&"Interrupt_Latency_Bound"));
        assert!(props.contains(&"Bottom_Half_Server"));
        assert!(props.contains(&"Critical_Section_Blocking"));

        // Each property resolves to its expected type.
        assert_eq!(
            standard_property_type("Spar_Timing", "ISR_Priority"),
            Some("aadlinteger")
        );
        assert_eq!(
            standard_property_type("Spar_Timing", "ISR_Execution_Time"),
            Some("Time_Range")
        );
        assert_eq!(
            standard_property_type("Spar_Timing", "Interrupt_Latency_Bound"),
            Some("Time")
        );
        assert_eq!(
            standard_property_type("Spar_Timing", "Bottom_Half_Server"),
            Some("reference (thread)")
        );
        assert_eq!(
            standard_property_type("Spar_Timing", "Critical_Section_Blocking"),
            Some("Time")
        );

        // Deliberately-wrong name returns None.
        assert_eq!(standard_property_type("Spar_Timing", "Nonexistent"), None);

        // Case-insensitive.
        assert_eq!(
            standard_property_type("spar_timing", "isr_priority"),
            Some("aadlinteger")
        );
    }

    #[test]
    fn test_standard_properties_in_spar_trace() {
        // Spar_Trace is a known property set.
        assert!(is_standard_property_set("Spar_Trace"));

        let props = standard_properties_in_set("Spar_Trace");
        assert_eq!(props.len(), 4);
        assert!(props.contains(&"Probe_Point"));
        assert!(props.contains(&"Expected_BCET"));
        assert!(props.contains(&"Expected_WCET"));
        assert!(props.contains(&"Expected_Mean"));

        // Each property resolves to its expected type.
        assert_eq!(
            standard_property_type("Spar_Trace", "Probe_Point"),
            Some("aadlboolean")
        );
        assert_eq!(
            standard_property_type("Spar_Trace", "Expected_BCET"),
            Some("Time")
        );
        assert_eq!(
            standard_property_type("Spar_Trace", "Expected_WCET"),
            Some("Time")
        );
        assert_eq!(
            standard_property_type("Spar_Trace", "Expected_Mean"),
            Some("Time")
        );

        // Deliberately-wrong name returns None.
        assert_eq!(standard_property_type("Spar_Trace", "Nonexistent"), None);

        // Case-insensitive.
        assert_eq!(
            standard_property_type("spar_trace", "probe_point"),
            Some("aadlboolean")
        );
    }

    #[test]
    fn test_standard_properties_in_spar_network() {
        // Spar_Network is a known property set.
        assert!(is_standard_property_set("Spar_Network"));

        let props = standard_properties_in_set("Spar_Network");
        assert_eq!(props.len(), 5);
        assert!(props.contains(&"Switch_Type"));
        assert!(props.contains(&"Queue_Depth"));
        assert!(props.contains(&"Forwarding_Latency"));
        assert!(props.contains(&"Output_Rate"));
        assert!(props.contains(&"WCTT_Budget"));

        // Each property resolves to its expected type.
        assert_eq!(
            standard_property_type("Spar_Network", "Switch_Type"),
            Some("enumeration (FIFO, Priority, TSN)")
        );
        assert_eq!(
            standard_property_type("Spar_Network", "Queue_Depth"),
            Some("aadlinteger")
        );
        assert_eq!(
            standard_property_type("Spar_Network", "Forwarding_Latency"),
            Some("Time_Range")
        );
        assert_eq!(
            standard_property_type("Spar_Network", "Output_Rate"),
            Some("Data_Rate")
        );
        assert_eq!(
            standard_property_type("Spar_Network", "WCTT_Budget"),
            Some("Time")
        );

        // Case-insensitive.
        assert_eq!(
            standard_property_type("spar_network", "switch_type"),
            Some("enumeration (FIFO, Priority, TSN)")
        );
    }

    #[test]
    fn test_spar_network_property_set_resolved_via_global_scope() {
        use crate::name::Name;
        use crate::resolver::{GlobalScope, ResolvedProperty};

        let scope =
            GlobalScope::from_trees(Vec::<std::sync::Arc<crate::item_tree::ItemTree>>::new());

        // Spar_Network::Switch_Type is resolvable without explicit `with`.
        let result = scope.resolve_property(&Name::new("Spar_Network"), &Name::new("Switch_Type"));
        assert!(
            matches!(result, ResolvedProperty::PropertyDef { .. }),
            "expected PropertyDef for Spar_Network::Switch_Type, got {:?}",
            result
        );
    }

    #[test]
    fn test_spar_network_unknown_property_returns_none() {
        use crate::name::Name;
        use crate::resolver::{GlobalScope, ResolvedProperty};

        // Lookup-table layer: unknown property in a known spar set is None.
        assert_eq!(standard_property_type("Spar_Network", "Nonexistent"), None);

        // Resolver layer: unknown property in a known spar set is Unresolved.
        let scope =
            GlobalScope::from_trees(Vec::<std::sync::Arc<crate::item_tree::ItemTree>>::new());
        let result = scope.resolve_property(&Name::new("Spar_Network"), &Name::new("Nonexistent"));
        assert!(
            matches!(result, ResolvedProperty::Unresolved),
            "expected Unresolved for Spar_Network::Nonexistent, got {:?}",
            result
        );
    }

    #[test]
    fn test_spar_property_sets_resolved_via_global_scope() {
        use crate::name::Name;
        use crate::resolver::{GlobalScope, ResolvedProperty};

        let scope =
            GlobalScope::from_trees(Vec::<std::sync::Arc<crate::item_tree::ItemTree>>::new());

        // Spar_Timing::ISR_Priority is resolvable without explicit `with`.
        let result = scope.resolve_property(&Name::new("Spar_Timing"), &Name::new("ISR_Priority"));
        assert!(
            matches!(result, ResolvedProperty::PropertyDef { .. }),
            "expected PropertyDef for Spar_Timing::ISR_Priority, got {:?}",
            result
        );

        // Spar_Trace::Probe_Point is resolvable without explicit `with`.
        let result = scope.resolve_property(&Name::new("Spar_Trace"), &Name::new("Probe_Point"));
        assert!(
            matches!(result, ResolvedProperty::PropertyDef { .. }),
            "expected PropertyDef for Spar_Trace::Probe_Point, got {:?}",
            result
        );

        // Deliberately-wrong name inside a known spar set is Unresolved.
        let result = scope.resolve_property(&Name::new("Spar_Timing"), &Name::new("Nonexistent"));
        assert!(
            matches!(result, ResolvedProperty::Unresolved),
            "expected Unresolved for Spar_Timing::Nonexistent, got {:?}",
            result
        );
    }

    #[test]
    fn test_standard_properties_in_spar_migration() {
        // Spar_Migration is a known property set.
        assert!(is_standard_property_set("Spar_Migration"));

        let props = standard_properties_in_set("Spar_Migration");
        assert_eq!(props.len(), 4);
        assert!(props.contains(&"Frozen"));
        assert!(props.contains(&"Mobile"));
        assert!(props.contains(&"Allowed_Targets"));
        assert!(props.contains(&"Pinned_Reason"));

        // Each property resolves to its expected type.
        assert_eq!(
            standard_property_type("Spar_Migration", "Frozen"),
            Some("aadlboolean")
        );
        assert_eq!(
            standard_property_type("Spar_Migration", "Mobile"),
            Some("aadlboolean")
        );
        assert_eq!(
            standard_property_type("Spar_Migration", "Allowed_Targets"),
            Some("list of reference (thread)")
        );
        assert_eq!(
            standard_property_type("Spar_Migration", "Pinned_Reason"),
            Some("aadlstring")
        );

        // Case-insensitive.
        assert_eq!(
            standard_property_type("spar_migration", "frozen"),
            Some("aadlboolean")
        );
        assert_eq!(
            standard_property_type("SPAR_MIGRATION", "PINNED_REASON"),
            Some("aadlstring")
        );
    }

    #[test]
    fn test_spar_migration_unknown_property_returns_none() {
        // Unknown property within a known spar_migration set.
        assert_eq!(
            standard_property_type("Spar_Migration", "Nonexistent"),
            None
        );
        assert_eq!(
            standard_property_type("Spar_Migration", "Migration_Cost"),
            None,
            "Migration_Cost is documented in §6.1 but deferred past commit 1; \
             must not resolve in the foundation property set"
        );
    }

    #[test]
    fn test_spar_migration_property_set_resolved_via_global_scope() {
        use crate::name::Name;
        use crate::resolver::{GlobalScope, ResolvedProperty};

        let scope =
            GlobalScope::from_trees(Vec::<std::sync::Arc<crate::item_tree::ItemTree>>::new());

        // Each Spar_Migration property is resolvable without explicit `with`.
        for prop_name in ["Frozen", "Mobile", "Allowed_Targets", "Pinned_Reason"] {
            let result =
                scope.resolve_property(&Name::new("Spar_Migration"), &Name::new(prop_name));
            assert!(
                matches!(result, ResolvedProperty::PropertyDef { .. }),
                "expected PropertyDef for Spar_Migration::{}, got {:?}",
                prop_name,
                result
            );
        }

        // Deliberately-wrong name inside a known spar set is Unresolved.
        let result =
            scope.resolve_property(&Name::new("Spar_Migration"), &Name::new("Nonexistent"));
        assert!(
            matches!(result, ResolvedProperty::Unresolved),
            "expected Unresolved for Spar_Migration::Nonexistent, got {:?}",
            result
        );

        // Case-insensitive resolution
        let result = scope.resolve_property(&Name::new("spar_migration"), &Name::new("frozen"));
        assert!(
            matches!(result, ResolvedProperty::PropertyDef { .. }),
            "expected case-insensitive match for Spar_Migration::Frozen, got {:?}",
            result
        );
    }

    #[test]
    fn test_standard_properties_in_spar_tsn() {
        // Spar_TSN is a known property set.
        assert!(is_standard_property_set("Spar_TSN"));

        let props = standard_properties_in_set("Spar_TSN");
        assert_eq!(props.len(), 9);
        assert!(props.contains(&"Stream_ID"));
        assert!(props.contains(&"Class_of_Service"));
        assert!(props.contains(&"Gate_Control_List"));
        assert!(props.contains(&"Max_Frame_Size"));
        assert!(props.contains(&"Frame_Preemption"));
        assert!(props.contains(&"Bandwidth_Reservation"));
        assert!(props.contains(&"Sync_Error"));
        assert!(props.contains(&"Hi_Credit"));
        assert!(props.contains(&"Lo_Credit"));

        // Each property resolves to its expected type.
        assert_eq!(
            standard_property_type("Spar_TSN", "Stream_ID"),
            Some("aadlinteger 0..2**32-1")
        );
        assert_eq!(
            standard_property_type("Spar_TSN", "Class_of_Service"),
            Some("aadlinteger 0..7")
        );
        assert_eq!(
            standard_property_type("Spar_TSN", "Gate_Control_List"),
            Some("aadlstring")
        );
        assert_eq!(
            standard_property_type("Spar_TSN", "Max_Frame_Size"),
            Some("aadlinteger units Size_Units")
        );
        assert_eq!(
            standard_property_type("Spar_TSN", "Frame_Preemption"),
            Some("aadlboolean")
        );
        assert_eq!(
            standard_property_type("Spar_TSN", "Bandwidth_Reservation"),
            Some("aadlinteger units Data_Rate_Units")
        );
        assert_eq!(
            standard_property_type("Spar_TSN", "Sync_Error"),
            Some("aadlinteger units Time_Units")
        );

        // Deliberately-wrong name returns None.
        assert_eq!(standard_property_type("Spar_TSN", "Nonexistent"), None);

        // Case-insensitive.
        assert_eq!(
            standard_property_type("spar_tsn", "stream_id"),
            Some("aadlinteger 0..2**32-1")
        );
        assert_eq!(
            standard_property_type("SPAR_TSN", "FRAME_PREEMPTION"),
            Some("aadlboolean")
        );
    }

    #[test]
    fn test_spar_tsn_property_set_resolved_via_global_scope() {
        use crate::name::Name;
        use crate::resolver::{GlobalScope, ResolvedProperty};

        let scope =
            GlobalScope::from_trees(Vec::<std::sync::Arc<crate::item_tree::ItemTree>>::new());

        // Each Spar_TSN property is resolvable without explicit `with`.
        for prop_name in [
            "Stream_ID",
            "Class_of_Service",
            "Gate_Control_List",
            "Max_Frame_Size",
            "Frame_Preemption",
            "Bandwidth_Reservation",
            "Sync_Error",
        ] {
            let result = scope.resolve_property(&Name::new("Spar_TSN"), &Name::new(prop_name));
            assert!(
                matches!(result, ResolvedProperty::PropertyDef { .. }),
                "expected PropertyDef for Spar_TSN::{}, got {:?}",
                prop_name,
                result
            );
        }

        // Deliberately-wrong name inside a known spar set is Unresolved.
        let result = scope.resolve_property(&Name::new("Spar_TSN"), &Name::new("Nonexistent"));
        assert!(
            matches!(result, ResolvedProperty::Unresolved),
            "expected Unresolved for Spar_TSN::Nonexistent, got {:?}",
            result
        );

        // Case-insensitive resolution.
        let result = scope.resolve_property(&Name::new("spar_tsn"), &Name::new("stream_id"));
        assert!(
            matches!(result, ResolvedProperty::PropertyDef { .. }),
            "expected case-insensitive match for Spar_TSN::Stream_ID, got {:?}",
            result
        );
    }

    #[test]
    fn test_standard_properties_in_spar_identity() {
        // Spar_Identity is a known property set (v0.10.0 trace-topology
        // foundation).
        assert!(is_standard_property_set("Spar_Identity"));

        let props = standard_properties_in_set("Spar_Identity");
        assert_eq!(props.len(), 8);
        assert!(props.contains(&"MAC_Address"));
        assert!(props.contains(&"VLAN_ID"));
        assert!(props.contains(&"Stream_Handle"));
        assert!(props.contains(&"Multicast_Group"));
        assert!(props.contains(&"LLDP_Chassis_Id"));
        assert!(props.contains(&"LLDP_Port_Id"));
        assert!(props.contains(&"IPv4_Address"));
        assert!(props.contains(&"IPv6_Address"));

        // Each property resolves to its expected type.
        assert_eq!(
            standard_property_type("Spar_Identity", "MAC_Address"),
            Some("aadlstring")
        );
        assert_eq!(
            standard_property_type("Spar_Identity", "VLAN_ID"),
            Some("aadlinteger 0 .. 4094")
        );
        assert_eq!(
            standard_property_type("Spar_Identity", "Stream_Handle"),
            Some("aadlinteger")
        );
        assert_eq!(
            standard_property_type("Spar_Identity", "Multicast_Group"),
            Some("aadlstring")
        );
        assert_eq!(
            standard_property_type("Spar_Identity", "LLDP_Chassis_Id"),
            Some("aadlstring")
        );
        assert_eq!(
            standard_property_type("Spar_Identity", "LLDP_Port_Id"),
            Some("aadlstring")
        );
        assert_eq!(
            standard_property_type("Spar_Identity", "IPv4_Address"),
            Some("aadlstring")
        );
        assert_eq!(
            standard_property_type("Spar_Identity", "IPv6_Address"),
            Some("aadlstring")
        );

        // Deliberately-wrong name returns None.
        assert_eq!(standard_property_type("Spar_Identity", "Nonexistent"), None);

        // Case-insensitive.
        assert_eq!(
            standard_property_type("spar_identity", "mac_address"),
            Some("aadlstring")
        );
        assert_eq!(
            standard_property_type("SPAR_IDENTITY", "VLAN_ID"),
            Some("aadlinteger 0 .. 4094")
        );
    }

    // rivet: verifies REQ-CODEGEN-WIT-OPTION-001
    #[test]
    fn test_wit_property_set_resolved() {
        use crate::name::Name;
        use crate::resolver::{GlobalScope, ResolvedProperty};

        assert_eq!(
            standard_property_type("wit", "Optional"),
            Some("aadlboolean")
        );
        assert_eq!(standard_property_type("wit", "Name"), Some("aadlstring"));
        let scope =
            GlobalScope::from_trees(Vec::<std::sync::Arc<crate::item_tree::ItemTree>>::new());
        let result = scope.resolve_property(&Name::new("Wit"), &Name::new("Optional"));
        assert!(
            matches!(result, ResolvedProperty::PropertyDef { .. }),
            "expected PropertyDef for Wit::Optional, got {result:?}"
        );
    }

    // rivet: verifies REQ-HANDSHAKE-TIMING-001
    #[test]
    fn test_spar_handshake_property_set_resolved() {
        use crate::name::Name;
        use crate::resolver::{GlobalScope, ResolvedProperty};

        let scope =
            GlobalScope::from_trees(Vec::<std::sync::Arc<crate::item_tree::ItemTree>>::new());
        for prop_name in [
            "Check_Period",
            "Monitor_Latency",
            "Decision_Time",
            "Comms_Time",
            "Actuation_Time",
            "Recovery_Time",
            "Margin",
            "Time_To_Irrecoverable",
        ] {
            assert_eq!(
                standard_property_type("spar_handshake", prop_name),
                Some("Time"),
                "Spar_Handshake::{prop_name}"
            );
            let result =
                scope.resolve_property(&Name::new("Spar_Handshake"), &Name::new(prop_name));
            assert!(
                matches!(result, ResolvedProperty::PropertyDef { .. }),
                "expected PropertyDef for Spar_Handshake::{prop_name}, got {result:?}"
            );
        }
        assert_eq!(standard_properties_in_set("Spar_Handshake").len(), 8);
    }

    #[test]
    fn test_spar_identity_property_set_resolved_via_global_scope() {
        use crate::name::Name;
        use crate::resolver::{GlobalScope, ResolvedProperty};

        let scope =
            GlobalScope::from_trees(Vec::<std::sync::Arc<crate::item_tree::ItemTree>>::new());

        // Each Spar_Identity property is resolvable without explicit `with`.
        for prop_name in [
            "MAC_Address",
            "VLAN_ID",
            "Stream_Handle",
            "Multicast_Group",
            "LLDP_Chassis_Id",
            "LLDP_Port_Id",
            "IPv4_Address",
            "IPv6_Address",
        ] {
            let result = scope.resolve_property(&Name::new("Spar_Identity"), &Name::new(prop_name));
            assert!(
                matches!(result, ResolvedProperty::PropertyDef { .. }),
                "expected PropertyDef for Spar_Identity::{}, got {:?}",
                prop_name,
                result
            );
        }

        // Deliberately-wrong name inside a known spar set is Unresolved.
        let result = scope.resolve_property(&Name::new("Spar_Identity"), &Name::new("Nonexistent"));
        assert!(
            matches!(result, ResolvedProperty::Unresolved),
            "expected Unresolved for Spar_Identity::Nonexistent, got {:?}",
            result
        );

        // Case-insensitive resolution.
        let result = scope.resolve_property(&Name::new("spar_identity"), &Name::new("mac_address"));
        assert!(
            matches!(result, ResolvedProperty::PropertyDef { .. }),
            "expected case-insensitive match for Spar_Identity::MAC_Address, got {:?}",
            result
        );
    }

    #[test]
    fn test_standard_properties_unknown_set() {
        let props = standard_properties_in_set("Nonexistent_Properties");
        assert!(props.is_empty());
    }

    #[test]
    fn test_standard_properties_case_insensitive() {
        let props = standard_properties_in_set("timing_properties");
        assert_eq!(props.len(), 12);
        assert!(props.contains(&"Period"));
    }

    #[test]
    fn test_all_standard_properties_total_count() {
        let all = all_standard_properties();
        // 12 + 13 + 14 + 14 + 8 + 25 + 4 + 13 + 5 + 4 + 5 + 4 + 1 + 9 + 8 = 139
        // (Timing + Communication + Memory + Deployment + Thread + Programming
        //  + Modeling + AADL_Project + Spar_Timing + Spar_Trace + Spar_Network
        //  + Spar_Migration + Spar_Power + Spar_TSN + Spar_Identity)
        // Thread_Properties: +1 for Locking_Protocol (v0.7.1 PIP/PCP).
        // Spar_Timing: +1 for Critical_Section_Blocking (v0.7.1 PIP/PCP).
        // Spar_Network: +1 for WCTT_Budget (Track D commit 4).
        // Spar_Power: +1 for Power_Budget (Track E commit 5/8 ranker).
        // Spar_TSN: +5 for Stream_ID, Class_of_Service, Gate_Control_List,
        //   Max_Frame_Size, Frame_Preemption (Track D Phase 2 v0.8.1 c1)
        //   +1 for Bandwidth_Reservation (Track D Phase 2 v0.8.1 c3, CBS).
        //   +1 for Sync_Error (v0.9.1 NC soundness, gPTP ε budget).
        // Spar_Identity: +6 for MAC_Address, VLAN_ID, Stream_Handle,
        //   Multicast_Group, LLDP_Chassis_Id, LLDP_Port_Id (v0.10.0
        //   trace-topology foundation, Track G).
        //   +2 for IPv4_Address, IPv6_Address (v0.10.x B-6, L3
        //   identity for the reconciler).
        // Spar_Handshake: +8 for the Eq. 3 timing terms (spar#749 b).
        // Wit: +2 for Optional and Name (#709 items 1e and 1f).
        assert_eq!(all.len(), 149);
    }

    #[test]
    fn test_all_standard_properties_have_correct_sets() {
        let all = all_standard_properties();
        for prop in &all {
            assert!(
                is_standard_property_set(prop.property_set),
                "property {} claims to be in set {} which is not standard",
                prop.name,
                prop.property_set
            );
        }
    }

    #[test]
    fn test_standard_property_type_lookup() {
        assert_eq!(
            standard_property_type("Timing_Properties", "Period"),
            Some("Time")
        );
        assert_eq!(
            standard_property_type("Timing_Properties", "Compute_Execution_Time"),
            Some("Time_Range")
        );
        assert_eq!(
            standard_property_type("Memory_Properties", "Data_Size"),
            Some("Size")
        );
        assert_eq!(
            standard_property_type("Thread_Properties", "Priority"),
            Some("aadlinteger")
        );

        // New property sets
        assert_eq!(
            standard_property_type("Programming_Properties", "Source_Language"),
            Some("list of Supported_Source_Languages")
        );
        assert_eq!(
            standard_property_type("Programming_Properties", "Compute_Entrypoint"),
            Some("classifier (subprogram classifier)")
        );
        assert_eq!(
            standard_property_type("Modeling_Properties", "Classifier_Matching_Rule"),
            Some("enumeration (Classifier_Match, Equivalence, Subset, Conversion, Complement)")
        );
        assert_eq!(
            standard_property_type("AADL_Project", "Max_Memory_Size"),
            Some("Size")
        );

        // New properties in existing sets
        assert_eq!(
            standard_property_type("Timing_Properties", "Clock_Jitter"),
            Some("Time")
        );
        assert_eq!(
            standard_property_type("Communication_Properties", "Latency"),
            Some("Time_Range")
        );
        assert_eq!(
            standard_property_type("Memory_Properties", "Base_Address"),
            Some("aadlinteger")
        );
        assert_eq!(
            standard_property_type("Deployment_Properties", "Preemptive_Scheduler"),
            Some("aadlboolean")
        );

        // Case-insensitive
        assert_eq!(
            standard_property_type("timing_properties", "period"),
            Some("Time")
        );
        assert_eq!(
            standard_property_type("programming_properties", "source_language"),
            Some("list of Supported_Source_Languages")
        );
        assert_eq!(
            standard_property_type("aadl_project", "max_urgency"),
            Some("aadlinteger")
        );

        // Not found
        assert_eq!(
            standard_property_type("Timing_Properties", "Nonexistent"),
            None
        );
        assert_eq!(standard_property_type("Nonexistent", "Period"), None);
    }

    #[test]
    fn test_standard_properties_resolved_via_global_scope() {
        use crate::name::Name;
        use crate::resolver::{GlobalScope, ResolvedProperty};

        // Build a GlobalScope with no item trees — standard properties
        // should still be registered automatically.
        let scope =
            GlobalScope::from_trees(Vec::<std::sync::Arc<crate::item_tree::ItemTree>>::new());

        // Resolve Timing_Properties::Period
        let result = scope.resolve_property(&Name::new("Timing_Properties"), &Name::new("Period"));
        assert!(
            matches!(result, ResolvedProperty::PropertyDef { .. }),
            "expected PropertyDef, got {:?}",
            result
        );

        // Resolve Deployment_Properties::Actual_Processor_Binding
        let result = scope.resolve_property(
            &Name::new("Deployment_Properties"),
            &Name::new("Actual_Processor_Binding"),
        );
        assert!(
            matches!(result, ResolvedProperty::PropertyDef { .. }),
            "expected PropertyDef, got {:?}",
            result
        );

        // Resolve Thread_Properties::Priority
        let result =
            scope.resolve_property(&Name::new("Thread_Properties"), &Name::new("Priority"));
        assert!(
            matches!(result, ResolvedProperty::PropertyDef { .. }),
            "expected PropertyDef, got {:?}",
            result
        );

        // Resolve new property sets
        let result = scope.resolve_property(
            &Name::new("Programming_Properties"),
            &Name::new("Source_Language"),
        );
        assert!(
            matches!(result, ResolvedProperty::PropertyDef { .. }),
            "expected PropertyDef for Programming_Properties::Source_Language, got {:?}",
            result
        );

        let result = scope.resolve_property(
            &Name::new("Modeling_Properties"),
            &Name::new("Classifier_Matching_Rule"),
        );
        assert!(
            matches!(result, ResolvedProperty::PropertyDef { .. }),
            "expected PropertyDef for Modeling_Properties::Classifier_Matching_Rule, got {:?}",
            result
        );

        let result =
            scope.resolve_property(&Name::new("AADL_Project"), &Name::new("Max_Memory_Size"));
        assert!(
            matches!(result, ResolvedProperty::PropertyDef { .. }),
            "expected PropertyDef for AADL_Project::Max_Memory_Size, got {:?}",
            result
        );

        // Case-insensitive resolution
        let result = scope.resolve_property(&Name::new("timing_properties"), &Name::new("period"));
        assert!(
            matches!(result, ResolvedProperty::PropertyDef { .. }),
            "expected case-insensitive match, got {:?}",
            result
        );

        let result = scope.resolve_property(&Name::new("aadl_project"), &Name::new("max_urgency"));
        assert!(
            matches!(result, ResolvedProperty::PropertyDef { .. }),
            "expected case-insensitive match for AADL_Project, got {:?}",
            result
        );

        // Unknown property in a standard set should be Unresolved
        let result =
            scope.resolve_property(&Name::new("Timing_Properties"), &Name::new("Nonexistent"));
        assert!(
            matches!(result, ResolvedProperty::Unresolved),
            "expected Unresolved, got {:?}",
            result
        );

        // Unknown property set should be Unresolved
        let result = scope.resolve_property(&Name::new("Custom_Properties"), &Name::new("Foo"));
        assert!(
            matches!(result, ResolvedProperty::Unresolved),
            "expected Unresolved, got {:?}",
            result
        );
    }
}
