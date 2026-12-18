//! Integration oracle for REQ-CODEGEN-WIT-RECORDS-001 (#319 items 4 & 7):
//! `Dispatch_Protocol`-derived lifecycle + WIT world ⟷ Rust `Guest` alignment.
//!
//! Two levels of oracle:
//! 1. **String alignment** (fast, always runs): the WIT world exports the exact
//!    lifecycle a thread's `Dispatch_Protocol` implies, and the generated
//!    bindings `impl Guest` names the matching methods.
//! 2. **Compiler-enforced** (`#[ignore]`, opt-in): emit the whole crate and run
//!    `cargo check`. wit-bindgen's `generate!` derives the `Guest` trait from
//!    the world, so a mangling / keyword / collision bug in the emitter is a
//!    compile error — the string test cannot catch a mismatch it replicates.
//!    Ignored because it shells out to `cargo` (network for the first build,
//!    disk for the target dir). Run with:
//!    `cargo test -p spar-codegen --test lifecycle_bindings -- --ignored`

use spar_codegen::rust_gen::{
    InterThreadRoute, PortRoute, RouteDir, generate_process_bindings, resolve_interthread_routes,
    resolve_port_routes,
};
use spar_codegen::wit_gen::generate_wit;
use spar_codegen::{CodegenConfig, OutputFormat, generate};
use spar_hir_def::instance::{ComponentInstanceIdx, SystemInstance};
use spar_hir_def::item_tree::ComponentCategory;
use spar_hir_def::name::Name;
use spar_hir_def::resolver::GlobalScope;

/// A process `Ctrl` with a Periodic thread and a Sporadic thread, so the two
/// lifecycle shapes are exercised in one model.
const LIFECYCLE_AADL: &str = r#"
package LifePkg
public
    thread PeriodicWorker
        properties
            Thread_Properties::Dispatch_Protocol => Periodic;
    end PeriodicWorker;

    thread implementation PeriodicWorker.Impl
    end PeriodicWorker.Impl;

    thread SporadicWorker
        properties
            Thread_Properties::Dispatch_Protocol => Sporadic;
    end SporadicWorker;

    thread implementation SporadicWorker.Impl
    end SporadicWorker.Impl;

    process Ctrl
    end Ctrl;

    process implementation Ctrl.Impl
        subcomponents
            pw: thread PeriodicWorker.Impl;
            sw: thread SporadicWorker.Impl;
    end Ctrl.Impl;

    system Top
    end Top;

    system implementation Top.Impl
        subcomponents
            ctrl: process Ctrl.Impl;
    end Top.Impl;
end LifePkg;
"#;

fn build(aadl: &str, pkg: &str, typ: &str, imp: &str) -> (GlobalScope, SystemInstance) {
    let db = spar_hir_def::HirDefDatabase::default();
    let sf = spar_base_db::SourceFile::new(&db, "life.aadl".to_string(), aadl.to_string());
    let tree = spar_hir_def::file_item_tree(&db, sf);
    let scope = GlobalScope::from_trees(vec![tree]);
    let inst =
        SystemInstance::instantiate(&scope, &Name::new(pkg), &Name::new(typ), &Name::new(imp));
    (scope, inst)
}

fn process_idx(inst: &SystemInstance) -> spar_hir_def::instance::ComponentInstanceIdx {
    inst.all_components()
        .find(|(_, c)| c.category == ComponentCategory::Process)
        .map(|(idx, _)| idx)
        .expect("model has a process")
}

/// Item 7: the WIT world exports the lifecycle each thread's `Dispatch_Protocol`
/// implies — Periodic → `compute` only; Sporadic → initialize/compute/finalize —
/// NOT the old opaque single `{thread}: func()`.
#[test]
fn world_exports_dispatch_derived_lifecycle() {
    let (scope, inst) = build(LIFECYCLE_AADL, "LifePkg", "Top", "Impl");
    let idx = process_idx(&inst);
    let wit = generate_wit(&inst, &scope, idx).expect("wit generation should succeed");
    let body = &wit.content;

    // Exports are keyed by the *subcomponent instance* name (`pw`, `sw`) — unique
    // within the process — not the thread type name.
    //
    // Periodic instance `pw`: compute only.
    assert!(
        body.contains("export pw-compute: func();"),
        "periodic instance must export compute:\n{body}"
    );
    assert!(
        !body.contains("export pw-initialize"),
        "periodic instance must NOT export initialize:\n{body}"
    );
    assert!(
        !body.contains("export pw-finalize"),
        "periodic instance must NOT export finalize:\n{body}"
    );

    // Sporadic instance `sw`: full lifecycle. If this fails with only `-compute`,
    // the Dispatch_Protocol did not resolve and defaulted to Periodic — a real
    // bug, not a fixture typo.
    for m in ["initialize", "compute", "finalize"] {
        assert!(
            body.contains(&format!("export sw-{m}: func();")),
            "sporadic instance must export {m} (Dispatch_Protocol must resolve):\n{body}"
        );
    }

    // The old opaque single-func export must be gone.
    assert!(
        !body.contains("export pw: func();"),
        "opaque per-thread export must be replaced by lifecycle exports:\n{body}"
    );
}

/// Items 4 & 7: the generated bindings crate root wires the world to Rust —
/// `generate!` + `impl Guest` (matching the world's lifecycle exports) + `export!`.
#[test]
fn bindings_wire_generate_guest_and_export() {
    let (scope, inst) = build(LIFECYCLE_AADL, "LifePkg", "Top", "Impl");
    let idx = process_idx(&inst);
    let file = generate_process_bindings(&inst, &scope, idx);
    let src = &file.content;

    assert_eq!(
        file.path, "crates/ctrl/src/lib.rs",
        "bindings land at the process crate root"
    );
    assert!(
        src.contains("wit_bindgen::generate!({"),
        "must invoke wit_bindgen::generate!:\n{src}"
    );
    assert!(
        src.contains("world: \"ctrl-world\","),
        "generate! must target the process world:\n{src}"
    );
    assert!(
        src.contains("impl Guest for Component {"),
        "must impl the world's Guest trait:\n{src}"
    );
    assert!(
        src.contains("export!(Component);"),
        "must export the component:\n{src}"
    );

    // Guest methods match the world exports (instance name; kebab `-` → snake `_`).
    assert!(
        src.contains("fn pw_compute()"),
        "periodic instance → single compute method:\n{src}"
    );
    for m in ["initialize", "compute", "finalize"] {
        assert!(
            src.contains(&format!("fn sw_{m}()")),
            "sporadic instance → {m} method:\n{src}"
        );
    }
    assert!(
        !src.contains("fn pw_initialize()"),
        "periodic instance must not get initialize:\n{src}"
    );
}

/// A RECORD-bearing, MULTI-PROCESS, mixed-dispatch model: `ProcA` has a
/// record-typed port (`Snapshot.Impl` = u32 + u8) and a Periodic thread; `ProcB`
/// has a scalar port and a Sporadic thread. This is what the compile oracle must
/// exercise — the requirement's subject is record interfaces, and two processes
/// surface wit-package / `../../wit/*.wit` path collisions a single-process
/// fixture never would.
const RECORDS_MP_AADL: &str = r#"
package MpkgRec
public
    data Word32
        properties
            Data_Size => 4 Bytes;
    end Word32;

    data Byte8
        properties
            Data_Size => 1 Bytes;
    end Byte8;

    data Snapshot
    end Snapshot;

    data implementation Snapshot.Impl
        subcomponents
            addr: data Word32;
            flags: data Byte8;
    end Snapshot.Impl;

    thread WorkerA
        properties
            Thread_Properties::Dispatch_Protocol => Periodic;
    end WorkerA;

    thread implementation WorkerA.Impl
    end WorkerA.Impl;

    thread WorkerB
        properties
            Thread_Properties::Dispatch_Protocol => Sporadic;
    end WorkerB;

    thread implementation WorkerB.Impl
    end WorkerB.Impl;

    process ProcA
        features
            snap_in: in data port Snapshot.Impl;
    end ProcA;

    process implementation ProcA.Impl
        subcomponents
            wa: thread WorkerA.Impl;
    end ProcA.Impl;

    process ProcB
        features
            count_in: in data port Word32;
    end ProcB;

    process implementation ProcB.Impl
        subcomponents
            wb: thread WorkerB.Impl;
    end ProcB.Impl;

    system Top
    end Top;

    system implementation Top.Impl
        subcomponents
            pa: process ProcA.Impl;
            pb: process ProcB.Impl;
    end Top.Impl;
end MpkgRec;
"#;

/// FULL-PATH data-plane fixture (REQ-CODEGEN-WIT-DATAPLANE-001). `Proc` has
/// scalar AND record boundary ports (in+out) connected through to the `e` (Echo)
/// thread's ports, PLUS the two blind-spot cases in one model:
///   * `e.unwired` — a thread In port with NO process connection → no route.
///   * `prod.p_out -> cons.c_in` — an inter-thread connection (both ends
///     `Some(...)`) → must be SKIPPED, not misrouted as a boundary port.
const DATAPLANE_AADL: &str = include_str!("../../../test-data/codegen/dataplane.aadl");

/// Find a thread instance by its subcomponent instance name.
fn thread_idx_by_name(inst: &SystemInstance, name: &str) -> ComponentInstanceIdx {
    inst.all_components()
        .find(|(_, c)| c.category == ComponentCategory::Thread && c.name.as_str() == name)
        .map(|(idx, _)| idx)
        .unwrap_or_else(|| panic!("model has a thread named `{name}`"))
}

/// ROUTING RESOLVER oracle (REQ-CODEGEN-WIT-DATAPLANE-001, oracle #1): the pure
/// `SystemInstance -> per-thread routes` resolver is asserted EXACT against the
/// full-path fixture, including the two blind spots. This is the executed proof
/// that the process<->thread topology traversal is correct BEFORE any bytes move
/// — a compile/exec oracle cannot localize a misrouted port the way this can.
#[test]
fn routing_resolver_is_exact_including_blind_spots() {
    let (_scope, inst) = build(DATAPLANE_AADL, "DpPkg", "Top", "Impl");

    // Echo thread: scalar in/out + record in/out, in process connection order.
    // `unwired` has no connection, so it MUST NOT appear.
    let echo = resolve_port_routes(&inst, thread_idx_by_name(&inst, "e"));
    let expected = vec![
        PortRoute {
            thread_feature: "din".into(),
            boundary_feature: "pin".into(),
            dir: RouteDir::In,
        },
        PortRoute {
            thread_feature: "dout".into(),
            boundary_feature: "pout".into(),
            dir: RouteDir::Out,
        },
        PortRoute {
            thread_feature: "rec_in".into(),
            boundary_feature: "psnap_in".into(),
            dir: RouteDir::In,
        },
        PortRoute {
            thread_feature: "rec_out".into(),
            boundary_feature: "psnap_out".into(),
            dir: RouteDir::Out,
        },
    ];
    assert_eq!(
        echo, expected,
        "Echo routes must be exact + in connection order, with `unwired` absent"
    );
    assert!(
        !echo.iter().any(|r| r.thread_feature == "unwired"),
        "unconnected thread port must yield no route: {echo:?}"
    );

    // Blind spot: the inter-thread connection `prod.p_out -> cons.c_in` has BOTH
    // ends `Some(...)`, so NEITHER thread sees it as a boundary route.
    let prod = resolve_port_routes(&inst, thread_idx_by_name(&inst, "prod"));
    let cons = resolve_port_routes(&inst, thread_idx_by_name(&inst, "cons"));
    assert!(
        prod.is_empty(),
        "producer's only connection is inter-thread → no boundary route: {prod:?}"
    );
    assert!(
        cons.is_empty(),
        "consumer's only connection is inter-thread → no boundary route: {cons:?}"
    );
}

/// The state/inter-thread fixture (REQ-CODEGEN-WIT-STATE-001): an Accum thread
/// (boundary in->out, for persistent state) plus a Producer->Consumer inter-thread
/// pair (`pr.po -> cn.ci`) whose value is observable at Consumer's boundary out.
const STATE_AADL: &str = include_str!("../../../test-data/codegen/state.aadl");

/// INTER-THREAD RESOLVER oracle (REQ-CODEGEN-WIT-STATE-001): `resolve_interthread_routes`
/// returns exactly the both-ends-`Some` connection `pr.po -> cn.ci`, and NOT the
/// boundary connections (which `resolve_port_routes` owns). Complements
/// `routing_resolver_is_exact_including_blind_spots`, which asserts these same
/// inter-thread connections are absent from the boundary routes.
#[test]
fn interthread_resolver_is_exact() {
    let (_scope, inst) = build(STATE_AADL, "StatePkg", "Top", "Impl");
    let idx = process_idx(&inst);
    let routes = resolve_interthread_routes(&inst, idx);
    assert_eq!(
        routes,
        vec![InterThreadRoute {
            src_thread: "pr".into(),
            src_feature: "po".into(),
            dst_thread: "cn".into(),
            dst_feature: "ci".into(),
        }],
        "only the both-ends-Some connection pr.po -> cn.ci is an inter-thread route"
    );
    // The boundary connections (acc_in->a.ai, a.ao->acc_out, src_in->pr.pi,
    // cn.co->sink_out) must NOT appear as inter-thread routes.
    assert_eq!(
        routes.len(),
        1,
        "boundary connections are not inter-thread: {routes:?}"
    );
    // And the buffer ident is stable/unique.
    assert_eq!(routes[0].buffer_ident(), "ITB_PR_PO__CN_CI");
}

/// MARSHALLING string oracle (REQ-CODEGEN-WIT-DATAPLANE-001): the generated Guest
/// `compute` reads In ports from the imported funcs before compute and writes Out
/// ports after — scalars directly, records via a `From`/`Into` bridge. This is the
/// fast (non-ignored) shape check; the compile + wasmtime-exec oracles prove it is
/// ABI-valid and that bytes actually flow.
#[test]
fn compute_body_marshals_scalar_and_record_ports() {
    let (scope, inst) = build(DATAPLANE_AADL, "DpPkg", "Top", "Impl");
    let idx = process_idx(&inst);
    let src = generate_process_bindings(&inst, &scope, idx).content;

    // Scalar In read + Out write, direct (no conversion).
    assert!(
        src.contains("ports.din = crate::dp_pkg::p::p_ports::pin();"),
        "scalar In port must be read from the imported func:\n{src}"
    );
    assert!(
        src.contains("crate::dp_pkg::p::p_ports::set_pout(ports.dout);"),
        "scalar Out port must be written to the imported func:\n{src}"
    );
    // Record In read + Out write, through the `.into()` bridge.
    assert!(
        src.contains("ports.rec_in = crate::dp_pkg::p::p_ports::psnap_in().into();"),
        "record In port must marshal through the From bridge:\n{src}"
    );
    assert!(
        src.contains("crate::dp_pkg::p::p_ports::set_psnap_out(ports.rec_out.into());"),
        "record Out port must marshal through the Into bridge:\n{src}"
    );
    // Both bridge directions are emitted for the record type.
    assert!(
        src.contains("impl From<crate::dp_pkg::p::p_ports::Snapshot> for crate::types::Snapshot")
            && src.contains(
                "impl From<crate::types::Snapshot> for crate::dp_pkg::p::p_ports::Snapshot"
            ),
        "both From directions for the record must be generated:\n{src}"
    );
    // The inter-thread threads (prod/cons) have NO marshalling — their only
    // connection is thread->thread, deferred. Their compute bodies must contain
    // no imported-port call.
    let prod_body = src
        .split("fn prod_compute()")
        .nth(1)
        .and_then(|s| s.split("fn ").next())
        .unwrap_or("");
    assert!(
        !prod_body.contains("p_ports::"),
        "inter-thread producer must not marshal any boundary port:\n{prod_body}"
    );
    // `unwired` (unconnected thread In port) must NOT be marshalled.
    assert!(
        !src.contains("ports.unwired ="),
        "unconnected thread port must not be marshalled:\n{src}"
    );
}

/// GOLDEN LOCK for the exec oracle (REQ-CODEGEN-WIT-DATAPLANE-001): the
/// out-of-workspace `codegen-exec-oracle` crate host-binds against a COMMITTED
/// `codegen-exec-oracle/wit/dp.wit` via `wasmtime::component::bindgen!` (compile
/// time), but `generate()` produces the WIT at runtime. This fast test asserts the
/// two cannot drift — `generate_wit` for the DATAPLANE process must reproduce the
/// committed fixture BYTE-FOR-BYTE. If codegen's WIT output changes, regenerate the
/// fixture (see the crate README) so the exec oracle keeps binding the real ABI.
#[test]
fn dataplane_wit_matches_exec_oracle_fixture() {
    let (scope, inst) = build(DATAPLANE_AADL, "DpPkg", "Top", "Impl");
    let idx = process_idx(&inst);
    let generated = generate_wit(&inst, &scope, idx)
        .expect("wit generation should succeed")
        .content;
    let committed = include_str!("../../../codegen-exec-oracle/wit/dp.wit");
    assert_eq!(
        generated, committed,
        "generated DATAPLANE WIT drifted from the committed exec-oracle fixture; \
         the wasmtime host `bindgen!` would bind a stale ABI. Regenerate \
         codegen-exec-oracle/wit/dp.wit."
    );
}

/// STATE fixture generates the persistent-state + inter-thread wiring
/// (REQ-CODEGEN-WIT-STATE-001): a per-thread `thread_local!` component instance
/// (reused across dispatches) and a `thread_local!` inter-thread buffer. Fast shape
/// check; the exec oracle proves state persists and the buffer carries the value.
#[test]
fn state_bindings_emit_threadlocal_and_interthread_buffer() {
    let (scope, inst) = build(STATE_AADL, "StatePkg", "Top", "Impl");
    let idx = process_idx(&inst);
    let src = generate_process_bindings(&inst, &scope, idx).content;

    // Persistent instance: each thread's component held in a thread_local RefCell,
    // borrowed per dispatch (not constructed fresh).
    assert!(
        src.contains(
            "static A_STATE: std::cell::RefCell<crate::a::ADefault> = \
             std::cell::RefCell::new(Default::default());"
        ),
        "Accum must hold a persistent thread_local instance:\n{src}"
    );
    assert!(
        src.contains("A_STATE.with(|__st| {")
            && src.contains("let mut component = __st.borrow_mut();"),
        "compute must borrow the persistent instance, not construct fresh:\n{src}"
    );
    assert!(
        !src.contains("let mut component = crate::a::ADefault;"),
        "must NOT fresh-construct the component:\n{src}"
    );
    // Inter-thread buffer: pr.po -> cn.ci carried by a thread_local buffer.
    assert!(
        src.contains("static ITB_PR_PO__CN_CI: std::cell::RefCell<u32>"),
        "inter-thread buffer must be declared:\n{src}"
    );
    assert!(
        src.contains("ITB_PR_PO__CN_CI.with(|__b| *__b.borrow_mut() = ports.po.clone());"),
        "producer must write its Out port to the buffer:\n{src}"
    );
    assert!(
        src.contains("ports.ci = ITB_PR_PO__CN_CI.with(|__b| __b.borrow().clone());"),
        "consumer must read its In port from the buffer:\n{src}"
    );
}

/// GOLDEN LOCK for the STATE exec oracle: `generate_wit` for the STATE process must
/// reproduce the committed `codegen-exec-oracle/wit/state.wit` byte-for-byte (the
/// `bindgen!` host binds against it). Same guard as the DATAPLANE golden lock.
#[test]
fn state_wit_matches_exec_oracle_fixture() {
    let (scope, inst) = build(STATE_AADL, "StatePkg", "Top", "Impl");
    let idx = process_idx(&inst);
    let generated = generate_wit(&inst, &scope, idx)
        .expect("wit generation should succeed")
        .content;
    let committed = include_str!("../../../codegen-exec-oracle/wit/state.wit");
    assert_eq!(
        generated, committed,
        "generated STATE WIT drifted from the committed exec-oracle fixture; \
         regenerate codegen-exec-oracle/wit/state.wit."
    );
}

/// COMPILE oracle for STATE (REQ-CODEGEN-WIT-STATE-001): the thread_local instance
/// reuse + inter-thread buffer wiring type-checks against real wit-bindgen output.
///
/// `#[ignore]` (shells out to cargo). Run with `-- --ignored`.
#[test]
#[ignore = "shells out to cargo check (network/disk); run with --ignored"]
fn emitted_state_crate_cargo_checks() {
    use std::process::Command;

    let (scope, inst) = build(STATE_AADL, "StatePkg", "Top", "Impl");
    let config = CodegenConfig {
        root_name: "st".into(),
        output_dir: "out".into(),
        format: OutputFormat::Both,
        verify: None,
        rivet: false,
        dry_run: true,
    };
    let out = generate(&inst, &scope, &config).expect("codegen should succeed");

    let root = std::env::temp_dir().join("spar-state-oracle");
    let _ = std::fs::remove_dir_all(&root);
    for f in &out.files {
        let path = root.join(&f.path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &f.content).unwrap();
    }

    let target_dir = std::env::temp_dir().join("spar-state-target");
    let status = Command::new("cargo")
        .arg("check")
        .current_dir(&root)
        .env("CARGO_INCREMENTAL", "0")
        .env("CARGO_TARGET_DIR", &target_dir)
        .status()
        .expect("failed to spawn cargo check");
    assert!(
        status.success(),
        "generated STATE crate failed to `cargo check` (thread_local/inter-thread \
         wiring broken); inspect {}",
        root.display()
    );
}

/// COMPILE oracle for the DATA PLANE (REQ-CODEGEN-WIT-DATAPLANE-001, oracle #2):
/// emit the DATAPLANE crate and `cargo check` it. This type-checks the marshalling
/// against the REAL wit-bindgen `generate!` output — the imported-func module path
/// (`crate::dp_pkg::p::p_ports::*`), the scalar-alias transparency, and the record
/// `From`/`Into` bridges. A wrong module path, port name, or bridge field is a
/// compile error here even when the string oracle above is green.
///
/// `#[ignore]` (shells out to cargo). Run:
///   `cargo test -p spar-codegen --test lifecycle_bindings -- --ignored`
#[test]
#[ignore = "shells out to cargo check (network/disk); run with --ignored"]
fn emitted_dataplane_crate_cargo_checks() {
    use std::process::Command;

    let (scope, inst) = build(DATAPLANE_AADL, "DpPkg", "Top", "Impl");
    let config = CodegenConfig {
        root_name: "dp".into(),
        output_dir: "out".into(),
        format: OutputFormat::Both,
        verify: None,
        rivet: false,
        dry_run: true,
    };
    let out = generate(&inst, &scope, &config).expect("codegen should succeed");

    let root = std::env::temp_dir().join("spar-dataplane-oracle");
    let _ = std::fs::remove_dir_all(&root);
    for f in &out.files {
        let path = root.join(&f.path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &f.content).unwrap();
    }

    let target_dir = std::env::temp_dir().join("spar-dataplane-target");
    let status = Command::new("cargo")
        .arg("check")
        .current_dir(&root)
        .env("CARGO_INCREMENTAL", "0")
        .env("CARGO_TARGET_DIR", &target_dir)
        .status()
        .expect("failed to spawn cargo check");

    assert!(
        status.success(),
        "generated data-plane crate failed to `cargo check` (marshalling/bridge \
         wiring is broken); inspect {}",
        root.display()
    );
}

/// #709 item 1d fixture: an enum port and a record with an enum field, both
/// marshalled through the process's imported functions. FrameData is
/// CamelCase so the Rust name must be wit-bindgen's (FrameData), not
/// to_pascal_case's (Framedata). Inline rather than under test-data, where
/// every first-party model needs rows from the OSATE oracle.
const ENUM_AADL: &str = r#"
package EnumPkg
public
  with Base_Types, Data_Model;

  data PilotCommand
    properties
      Data_Model::Data_Representation => Enum;
      Data_Model::Enumerators => ("arm", "request_takeoff", "terminate");
  end PilotCommand;

  data FrameData
  end FrameData;

  data implementation FrameData.Impl
    subcomponents
      seq: data Base_Types::Unsigned_32;
      cmd: data PilotCommand;
  end FrameData.Impl;

  thread Echo
    features
      cin: in data port PilotCommand;
      cout: out data port PilotCommand;
      fin: in data port FrameData.Impl;
      fout: out data port FrameData.Impl;
  end Echo;

  thread implementation Echo.Impl
  end Echo.Impl;

  process P
    features
      pcin: in data port PilotCommand;
      pcout: out data port PilotCommand;
      pfin: in data port FrameData.Impl;
      pfout: out data port FrameData.Impl;
  end P;

  process implementation P.Impl
    subcomponents
      e: thread Echo.Impl;
    connections
      c1: port pcin -> e.cin;
      c2: port e.cout -> pcout;
      c3: port pfin -> e.fin;
      c4: port e.fout -> pfout;
  end P.Impl;

  system Top
  end Top;

  system implementation Top.Impl
    subcomponents
      p: process P.Impl;
  end Top.Impl;
end EnumPkg;
"#;

/// COMPILER-ENFORCED oracle for enums (opt-in, #709 item 1d): emit the crate
/// for an enum port and a record with an enum field, and `cargo check` it
/// against the real wit-bindgen output. A Rust enum or struct name that differs
/// from wit-bindgen's, a missing variant arm in a `From` bridge, or a field
/// that is not converted is a compile error here.
///
/// `#[ignore]` (shells out to cargo). Run:
///   `cargo test -p spar-codegen --test lifecycle_bindings -- --ignored`
// rivet: verifies REQ-CODEGEN-WIT-ENUM-001
#[test]
#[ignore = "shells out to cargo check (network/disk); run with --ignored"]
fn emitted_enum_crate_cargo_checks() {
    use std::process::Command;

    let (scope, inst) = build(ENUM_AADL, "EnumPkg", "Top", "Impl");
    let config = CodegenConfig {
        root_name: "en".into(),
        output_dir: "out".into(),
        format: OutputFormat::Both,
        verify: None,
        rivet: false,
        dry_run: true,
    };
    let out = generate(&inst, &scope, &config).expect("codegen should succeed");
    let wit = out
        .files
        .iter()
        .find(|f| f.path.ends_with(".wit"))
        .map(|f| f.content.as_str())
        .expect("a WIT file");
    assert!(wit.contains("enum pilot-command {"), "{wit}");
    assert!(wit.contains("record frame-data {"), "{wit}");

    let root = std::env::temp_dir().join("spar-enum-oracle");
    let _ = std::fs::remove_dir_all(&root);
    for f in &out.files {
        let path = root.join(&f.path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &f.content).unwrap();
    }

    let target_dir = std::env::temp_dir().join("spar-dataplane-target");
    let status = Command::new("cargo")
        .arg("check")
        .current_dir(&root)
        .env("CARGO_INCREMENTAL", "0")
        .env("CARGO_TARGET_DIR", &target_dir)
        .status()
        .expect("failed to spawn cargo check");

    assert!(
        status.success(),
        "generated enum crate failed to `cargo check` (enum or record naming, or a \
         bridge, does not match wit-bindgen); inspect {}",
        root.display()
    );
}

/// #709 item 1e fixture: a record whose optional fields are a scalar, a
/// record and an enum, marshalled both ways through the process's imported
/// functions; `flight_mode` is renamed `mode` by Wit::Name (item 1f).
const OPTION_AADL: &str = r#"
package OptPkg
public
  with Base_Types, Data_Model;

  data Phase
    properties
      Data_Model::Data_Representation => Enum;
      Data_Model::Enumerators => ("hold", "land");
  end Phase;

  data Vec3
  end Vec3;

  data implementation Vec3.Impl
    subcomponents
      x: data Base_Types::Float_32;
      y: data Base_Types::Float_32;
      z: data Base_Types::Float_32;
  end Vec3.Impl;

  data SensorFrame
  end SensorFrame;

  data implementation SensorFrame.Impl
    subcomponents
      dt_s: data Base_Types::Float_32;
      battery_v: data Base_Types::Float_32 {Wit::Optional => true;};
      position_ned: data Vec3.Impl {Wit::Optional => true;};
      phase: data Phase {Wit::Optional => true;};
      flight_mode: data Base_Types::Unsigned_8 {Wit::Name => "mode";};
  end SensorFrame.Impl;

  thread Echo
    features
      fin: in data port SensorFrame.Impl;
      fout: out data port SensorFrame.Impl;
  end Echo;

  thread implementation Echo.Impl
  end Echo.Impl;

  process P
    features
      pfin: in data port SensorFrame.Impl;
      pfout: out data port SensorFrame.Impl;
  end P;

  process implementation P.Impl
    subcomponents
      e: thread Echo.Impl;
    connections
      c1: port pfin -> e.fin;
      c2: port e.fout -> pfout;
  end P.Impl;

  system Top
  end Top;

  system implementation Top.Impl
    subcomponents
      p: process P.Impl;
  end Top.Impl;
end OptPkg;
"#;

/// COMPILER-ENFORCED oracle for optional fields (opt-in, #709 item 1e): emit
/// the crate and `cargo check` it against the real wit-bindgen output. A Rust
/// field that is not `Option<T>` where the binding's is, or an optional record
/// or enum copied without converting inside the `Option`, is a compile error;
/// so is a renamed field (item 1f) whose Rust name differs from the binding's.
///
/// `#[ignore]` (shells out to cargo). Run:
///   `cargo test -p spar-codegen --test lifecycle_bindings -- --ignored`
// rivet: verifies REQ-CODEGEN-WIT-OPTION-001
// rivet: verifies REQ-CODEGEN-WIT-FIELD-NAME-001
#[test]
#[ignore = "shells out to cargo check (network/disk); run with --ignored"]
fn emitted_option_crate_cargo_checks() {
    use std::process::Command;

    let (scope, inst) = build(OPTION_AADL, "OptPkg", "Top", "Impl");
    let config = CodegenConfig {
        root_name: "opt".into(),
        output_dir: "out".into(),
        format: OutputFormat::Both,
        verify: None,
        rivet: false,
        dry_run: true,
    };
    let out = generate(&inst, &scope, &config).expect("codegen should succeed");
    let wit = out
        .files
        .iter()
        .find(|f| f.path.ends_with(".wit"))
        .map(|f| f.content.as_str())
        .expect("a WIT file");
    assert!(wit.contains("position-ned: option<vec3>,"), "{wit}");
    assert!(wit.contains("phase: option<phase>,"), "{wit}");
    assert!(
        wit.contains("        mode: u8,\n"),
        "Wit::Name field (#709 1f):\n{wit}"
    );

    let root = std::env::temp_dir().join("spar-option-oracle");
    let _ = std::fs::remove_dir_all(&root);
    for f in &out.files {
        let path = root.join(&f.path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &f.content).unwrap();
    }

    let target_dir = std::env::temp_dir().join("spar-dataplane-target");
    let status = Command::new("cargo")
        .arg("check")
        .current_dir(&root)
        .env("CARGO_INCREMENTAL", "0")
        .env("CARGO_TARGET_DIR", &target_dir)
        .status()
        .expect("failed to spawn cargo check");

    assert!(
        status.success(),
        "generated option crate failed to `cargo check` (an optional field's type \
         or its bridge does not match wit-bindgen); inspect {}",
        root.display()
    );
}

/// A model with an OPAQUE top-level port (a `data` type with no Data_Size and no
/// subcomponents). This is the negative control for the no_alloc oracle: wit_gen
/// deliberately keeps the `list<u8>` fallback here (P2a), so the generated WIT
/// MUST contain `list<u8>` — proving the no-alloc check can actually fire.
const OPAQUE_PORT_AADL: &str = r#"
package OpaquePkg
public
    data Blob
    end Blob;

    thread Worker
        properties
            Thread_Properties::Dispatch_Protocol => Periodic;
    end Worker;

    thread implementation Worker.Impl
    end Worker.Impl;

    process Proc
        features
            blob_in: in data port Blob;
    end Proc;

    process implementation Proc.Impl
        subcomponents
            w: thread Worker.Impl;
    end Proc.Impl;

    system Top
    end Top;

    system implementation Top.Impl
        subcomponents
            p: process Proc.Impl;
    end Top.Impl;
end OpaquePkg;
"#;

/// NO-ALLOC ORACLE (REQ-CODEGEN-WIT-RECORDS-002 item 3c). The sound signal is at
/// the WIT level: `list`/`string` are the only unbounded canonical-ABI types (the
/// ones forcing dynamic `cabi_realloc`); everything scalar/record is bounded. A
/// probe (2026-07-08) showed the wasm `cabi_realloc` SYMBOL is unconditional
/// wit-bindgen-rt glue — present in both alloc and no-alloc components — so a
/// symbol check cannot discriminate. This checks the WIT instead.
#[test]
fn no_alloc_all_scalar_record_model_has_no_unbounded_wit_types() {
    let (scope, inst) = build(RECORDS_MP_AADL, "MpkgRec", "Top", "Impl");
    // Check every process's generated WIT.
    let mut checked = 0;
    for (idx, comp) in inst.all_components() {
        if comp.category != ComponentCategory::Process {
            continue;
        }
        let wit = generate_wit(&inst, &scope, idx).expect("wit generation should succeed");
        assert!(
            !wit.content.contains("list<") && !wit.content.contains("string"),
            "all-scalar/record model must emit no unbounded (list/string) WIT \
             types:\n{}",
            wit.content
        );
        checked += 1;
    }
    assert_eq!(checked, 2, "fixture has two processes");
}

/// Negative control: the no_alloc oracle can fire. An opaque top-level port keeps
/// the `list<u8>` fallback, so its WIT MUST contain `list<u8>` — confirming the
/// assertion above is not vacuous, and marking the scope boundary (opaque ports
/// are out of the no-alloc guarantee).
#[test]
fn no_alloc_opaque_port_model_does_contain_list_fallback() {
    let (scope, inst) = build(OPAQUE_PORT_AADL, "OpaquePkg", "Top", "Impl");
    let idx = process_idx(&inst);
    let wit = generate_wit(&inst, &scope, idx).expect("wit generation should succeed");
    assert!(
        wit.content.contains("list<u8>"),
        "opaque port must fall back to list<u8> (negative control):\n{}",
        wit.content
    );
}

/// COMPILER-ENFORCED oracle (opt-in): emit the full crate and `cargo check` it.
/// This is the real item-4/7 gate — it runs wit-bindgen's `generate!`, so the
/// `impl Guest` is type-checked against the world. A name-mangling or keyword
/// bug in the emitter fails here even when the string test above is green.
///
/// Uses the RECORD-bearing, MULTI-PROCESS fixture so the check covers a bindings
/// crate whose world imports a WIT `record` interface, and two member crates with
/// distinct wit packages — not just the portless single-process alignment case.
///
/// `#[ignore]` because it shells out to cargo. Run:
///   `cargo test -p spar-codegen --test lifecycle_bindings -- --ignored`
#[test]
#[ignore = "shells out to cargo check (network/disk); run with --ignored"]
fn emitted_crate_cargo_checks() {
    use std::process::Command;

    let (scope, inst) = build(RECORDS_MP_AADL, "MpkgRec", "Top", "Impl");
    let config = CodegenConfig {
        root_name: "life".into(),
        output_dir: "out".into(),
        format: OutputFormat::Both,
        verify: None,
        rivet: false,
        dry_run: true,
    };
    let out = generate(&inst, &scope, &config).expect("codegen should succeed");

    // Materialize the emitted workspace into a temp dir.
    let root = std::env::temp_dir().join("spar-p3-bindings-oracle");
    let _ = std::fs::remove_dir_all(&root);
    for f in &out.files {
        let path = root.join(&f.path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &f.content).unwrap();
    }

    // A dedicated target dir on the internal disk avoids the global 512GB
    // redirect (which may be full) and file-lock contention.
    let target_dir = std::env::temp_dir().join("spar-p3-bindings-target");
    let status = Command::new("cargo")
        .arg("check")
        .current_dir(&root)
        .env("CARGO_INCREMENTAL", "0")
        .env("CARGO_TARGET_DIR", &target_dir)
        .status()
        .expect("failed to spawn cargo check");

    assert!(
        status.success(),
        "generated crate failed to `cargo check` (world⟷Guest wiring is broken); \
         inspect {}",
        root.display()
    );
}

/// STRONGER EVIDENCE (opt-in, not a completion gate): the emitted crate builds all
/// the way to the real deployment target `wasm32-wasip2` — proving the records +
/// bindings + delegation + DATA-PLANE MARSHALLING survive componentization, not
/// just a host type-check. Uses the DATAPLANE fixture (scalar + record boundary
/// ports routed through to a thread) so the componentized artifact actually
/// contains the marshalling code; this is also the artifact the out-of-workspace
/// wasmtime exec oracle builds and runs (REQ-CODEGEN-WIT-DATAPLANE-001).
///
/// `#[ignore]` — needs the wasm32-wasip2 target + shells out to cargo. Run:
///   `cargo test -p spar-codegen --test lifecycle_bindings -- --ignored`
#[test]
#[ignore = "needs wasm32-wasip2 target + shells out to cargo; run with --ignored"]
fn emitted_crate_builds_to_wasm32_wasip2() {
    use std::process::Command;

    let (scope, inst) = build(DATAPLANE_AADL, "DpPkg", "Top", "Impl");
    let config = CodegenConfig {
        root_name: "dp".into(),
        output_dir: "out".into(),
        format: OutputFormat::Both,
        verify: None,
        rivet: false,
        dry_run: true,
    };
    let out = generate(&inst, &scope, &config).expect("codegen should succeed");

    let root = std::env::temp_dir().join("spar-dataplane-wasm-oracle");
    let _ = std::fs::remove_dir_all(&root);
    for f in &out.files {
        let path = root.join(&f.path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &f.content).unwrap();
    }

    let target_dir = std::env::temp_dir().join("spar-dataplane-wasm-target");
    let status = Command::new("cargo")
        .arg("build")
        .arg("--target")
        .arg("wasm32-wasip2")
        .current_dir(&root)
        .env("CARGO_INCREMENTAL", "0")
        .env("CARGO_TARGET_DIR", &target_dir)
        .status()
        .expect("failed to spawn cargo build");

    assert!(
        status.success(),
        "generated data-plane crate failed to build to wasm32-wasip2; inspect {}",
        root.display()
    );
}

/// #543: two subsystems `left` and `right`, each with a process `app` (ports
/// routed to and from its thread `t`). On origin/main both `app`s wrote
/// `wit/app.wit` and `crates/app/*`, and the workspace listed `crates/app`
/// twice. Each process now gets its own crate and its own WIT package.
const TWO_SUBSYSTEMS_AADL: &str = r#"
package TwoSub
public
    data Reading
        properties
            Data_Size => 4 Bytes;
    end Reading;
    processor Cpu
    end Cpu;
    thread W
        features
            raw: in data port Reading;
            clean: out data port Reading;
        properties
            Dispatch_Protocol => Periodic;
            Period => 10 ms;
    end W;
    process P
        features
            raw: in data port Reading;
            clean: out data port Reading;
    end P;
    process implementation P.Impl
        subcomponents
            t: thread W;
        connections
            c_in: port raw -> t.raw;
            c_out: port t.clean -> clean;
    end P.Impl;
    system Node
    end Node;
    system implementation Node.Impl
        subcomponents
            cpu: processor Cpu;
            app: process P.Impl;
        properties
            Actual_Processor_Binding => (reference (cpu)) applies to app.t;
    end Node.Impl;
    system Top
    end Top;
    system implementation Top.Impl
        subcomponents
            left: system Node.Impl;
            right: system Node.Impl;
    end Top.Impl;
end TwoSub;
"#;

fn two_subsystem_files() -> Vec<spar_codegen::GeneratedFile> {
    let (scope, inst) = build(TWO_SUBSYSTEMS_AADL, "TwoSub", "Top", "Impl");
    let config = CodegenConfig {
        root_name: "two".into(),
        output_dir: "out".into(),
        format: OutputFormat::Both,
        verify: None,
        rivet: false,
        dry_run: true,
    };
    generate(&inst, &scope, &config)
        .expect("codegen should succeed")
        .files
}

/// Each process's WIT file parses on its own and declares its own package,
/// and each crate's bindings load its own world from its own file.
// rivet: verifies REQ-CODEGEN-OUTPUT-PATHS-UNIQUE-001
#[test]
fn two_same_named_processes_get_their_own_wit_package_and_world() {
    let files = two_subsystem_files();
    for side in ["left", "right"] {
        let wit = files
            .iter()
            .find(|f| f.path == format!("wit/{side}-app.wit"))
            .unwrap_or_else(|| panic!("no wit/{side}-app.wit"));
        let mut resolve = wit_parser::Resolve::new();
        resolve
            .push_str(&wit.path, &wit.content)
            .unwrap_or_else(|e| panic!("{} is not valid WIT: {e}\n{}", wit.path, wit.content));
        assert!(
            wit.content
                .contains(&format!("package two-sub:{side}-app;")),
            "{}",
            wit.content
        );
        let lib = files
            .iter()
            .find(|f| f.path == format!("crates/{side}_app/src/lib.rs"))
            .unwrap_or_else(|| panic!("no crates/{side}_app/src/lib.rs"));
        assert!(
            lib.content
                .contains(&format!("world: \"{side}-app-world\""))
                && lib
                    .content
                    .contains(&format!("path: \"../../wit/{side}-app.wit\""))
                && lib
                    .content
                    .contains(&format!("crate::two_sub::{side}_app::{side}_app_ports")),
            "{}",
            lib.content
        );
    }
}

/// COMPILE oracle for #543: the two-subsystem workspace `cargo check`s with
/// `-D warnings`. On origin/main cargo rejects its root `Cargo.toml`
/// (`duplicate key` `app`), and an instance-path crate name spelt with `__`
/// would trip rustc's `non_snake_case`.
///
/// `#[ignore]` (shells out to cargo). Run:
///   `cargo test -p spar-codegen --test lifecycle_bindings -- --ignored`
// rivet: verifies REQ-CODEGEN-OUTPUT-PATHS-UNIQUE-001
#[test]
#[ignore = "shells out to cargo check (network/disk); run with --ignored"]
fn emitted_two_subsystem_workspace_cargo_checks() {
    use std::process::Command;

    let files = two_subsystem_files();
    let root = std::env::temp_dir().join("spar-543-two-subsystem-oracle");
    let _ = std::fs::remove_dir_all(&root);
    for f in &files {
        let path = root.join(&f.path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &f.content).unwrap();
    }

    let target_dir = std::env::temp_dir().join("spar-543-two-subsystem-target");
    let status = Command::new("cargo")
        .arg("check")
        .current_dir(&root)
        .env("CARGO_INCREMENTAL", "0")
        .env("CARGO_TARGET_DIR", &target_dir)
        .env("RUSTFLAGS", "-D warnings")
        .status()
        .expect("failed to spawn cargo check");
    assert!(
        status.success(),
        "generated two-subsystem workspace failed to `cargo check`; inspect {}",
        root.display()
    );
    let _ = std::fs::remove_dir_all(&root);
}
