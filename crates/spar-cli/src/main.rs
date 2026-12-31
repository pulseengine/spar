mod arch_v1;
mod assertion;
mod diff;
mod explain;
mod insight;
mod lsp;
mod refactor;
mod sarif;
mod verify;
mod zwinger_profile;

// Re-export shared modules from the library so the binary keeps using
// the `crate::moves::…` / `crate::variants_bridge::…` paths in its
// existing call sites without duplicating module bodies. The lib
// (spar_cli) is the canonical home; spar-mcp consumes the same surface.
use spar_cli::moves;
#[allow(unused_imports)]
use spar_cli::variants_bridge;

use std::{env, fs, process};

use serde::Serialize;

/// `schema_version` of the `instance` and `analyze` JSON outputs. The
/// contract is docs/contracts/spar-instance-json-v1.md: removing or renaming
/// a key, or changing a value's type, raises it; adding a key does not (#673).
const JSON_SCHEMA_VERSION: u32 = 1;

/// Top-level JSON output for `spar analyze --format json`.
#[derive(Serialize)]
struct AnalyzeJsonOutput {
    schema_version: u32,
    root: String,
    packages: Vec<spar_hir::Package>,
    instance: Option<spar_hir::InstanceNode>,
    diagnostics: Vec<spar_analysis::AnalysisDiagnostic>,
}

/// JSON output for `spar instance --format json --analyze` (#472).
///
/// Carries the instance tree PLUS the analysis diagnostics, so the structured
/// arm renders the same verdict the text arm prints. The top-level
/// `diagnostics` here are the ANALYSIS diagnostics (matching `AnalyzeJsonOutput`
/// and the `analyze --format json` payload rivet consumes); the instance tree's
/// own per-node `diagnostics` remain the instantiation diagnostics. Without
/// `--analyze`, `instance --format json` still emits the bare instance tree,
/// byte-identical to before this struct existed.
#[derive(Serialize)]
struct InstanceAnalyzeJsonOutput {
    schema_version: u32,
    instance: spar_hir::InstanceNode,
    diagnostics: Vec<spar_analysis::AnalysisDiagnostic>,
}

/// JSON output for `spar instance --format json` without `--analyze`: the
/// root instance node with `schema_version` beside its own keys. Child nodes
/// do not repeat it.
#[derive(Serialize)]
struct InstanceJsonOutput {
    schema_version: u32,
    #[serde(flatten)]
    instance: spar_hir::InstanceNode,
}

/// Report an unresolvable `--root` and exit non-zero, listing what IS available.
///
/// #417: `Database::instantiate` used to return a fabricated root for any string,
/// so this path printed `null` (or a plausible empty model) and exited 0. A typo'd
/// root was indistinguishable from an empty system.
fn die_unresolvable_root(root: &str, db: &spar_hir::Database) -> ! {
    report_unresolvable_root(root, db);
    std::process::exit(2);
}

/// The message of [`die_unresolvable_root`], without its exit.
fn report_unresolvable_root(root: &str, db: &spar_hir::Database) {
    eprintln!("error: cannot instantiate root '{root}'");
    eprintln!("       no component implementation with that qualified name was found");
    let mut candidates: Vec<String> = Vec::new();
    for pkg in db.packages() {
        for imp in &pkg.component_impls {
            candidates.push(format!("{}::{}", pkg.name, imp.name));
        }
    }
    candidates.sort();
    if candidates.is_empty() {
        eprintln!("       the input declares no component implementations at all");
    } else {
        eprintln!("       available implementations ({}):", candidates.len());
        for c in candidates.iter().take(25) {
            eprintln!("         {c}");
        }
        if candidates.len() > 25 {
            eprintln!("         … and {} more", candidates.len() - 25);
        }
    }
}

/// Exit 1 if the model is over the limit: a part of it must not be analyzed.
fn die_too_many_instances(e: spar_hir_def::instance::TooManyInstances) -> ! {
    eprintln!("error: {e}");
    eprintln!("       raise the limit with --max-instances <n>");
    process::exit(1);
}

/// Instantiate the root for a command that shows what is wrong with the model
/// itself: `analyze` and `instance`. Every other one goes through
/// [`instantiate_or_exit`].
fn instantiate_to_report(
    scope: &spar_hir_def::GlobalScope,
    package: &spar_hir_def::Name,
    type_name: &spar_hir_def::Name,
    impl_name: &spar_hir_def::Name,
) -> spar_hir_def::instance::SystemInstance {
    spar_hir_def::instance::SystemInstance::try_instantiate(
        scope,
        package,
        type_name,
        impl_name,
        spar_cli::load::max_instances(),
    )
    .unwrap_or_else(|e| die_too_many_instances(e))
}

/// Exit 1 with the reasons if the model is not complete. `instance` shows what
/// it could build first.
fn exit_if_incomplete(inst: &spar_hir_def::instance::SystemInstance) {
    if let Some(report) = spar_analysis::refusal::refusal(inst) {
        eprint!("{report}");
        eprintln!("The instance is not complete: spar cannot build or read all of the model");
        process::exit(1);
    }
}

/// Instantiate the root, or exit 1 if the model is over the limit, if a part
/// of it is missing, or if it holds a value spar cannot read: a result for
/// `verb` would be one about another model
/// (REQ-CLI-NO-RESULT-FOR-INCOMPLETE-MODEL-001).
fn instantiate_or_exit(
    verb: &str,
    scope: &spar_hir_def::GlobalScope,
    package: &spar_hir_def::Name,
    type_name: &spar_hir_def::Name,
    impl_name: &spar_hir_def::Name,
) -> spar_hir_def::instance::SystemInstance {
    let inst = instantiate_to_report(scope, package, type_name, impl_name);
    if let Some(report) = spar_analysis::refusal::refusal(&inst) {
        eprint!("{report}");
        eprintln!("Cannot {verb}: spar cannot build or read all of the model");
        process::exit(1);
    }
    eprint!("{}", spar_analysis::refusal::not_checked(&inst));
    inst
}

/// Take `--max-instances <n>` out of the arguments. It is read here because it
/// means the same for every command that instantiates a model.
fn take_max_instances(args: &mut Vec<String>) {
    let Some(at) = args.iter().position(|a| a == "--max-instances") else {
        return;
    };
    let value = args.get(at + 1).and_then(|v| v.parse().ok());
    let Some(value) = value.filter(|v| *v > 0) else {
        eprintln!("--max-instances needs a whole number above 0");
        process::exit(2);
    };
    args.drain(at..at + 2);
    let _ = spar_cli::load::MAX_INSTANCES.set(value);
}

fn main() {
    let mut args: Vec<String> = env::args().collect();
    take_max_instances(&mut args);

    if args.len() < 2 {
        print_usage();
        process::exit(1);
    }

    // Dispatch and `--help` read the SAME table (REQ-CLI-SURFACE-001).
    //
    // They used to be two hand-maintained lists — a `match` here and a run of
    // `eprintln!`s in `print_usage` — and they drifted: `sysml2`, `extract`,
    // `generate` and `version` all dispatched while appearing nowhere in the
    // help, which made the entire SysML v2 surface (8378 LOC, 276 tests)
    // undiscoverable to anyone who had not read this file.
    //
    // A guard comparing the two lists would have caught that. Sharing one list
    // means there is nothing left to compare: a command that dispatches is
    // documented by construction, and adding one without a description does
    // not compile.
    if let Some((name, desc, run)) = COMMANDS.iter().find(|(name, _, _)| *name == args[1]) {
        let tail = &args[2..];
        // #508: `--help` is a request, not an unknown option. The CLI baseline
        // is exit 0 with the usage on stdout. Commands with their own help
        // text keep it.
        if !SELF_HELP.contains(name) && tail.iter().any(|a| a == "--help" || a == "-h") {
            println!("spar {name} — {desc}");
            println!();
            println!("Run `spar --help` for every command.");
            process::exit(0);
        }
        run(tail);
        return;
    }

    match args[1].as_str() {
        "help" | "--help" | "-h" => {
            print_usage();
            process::exit(0);
        }
        // #422: a tool result cited as evidence must carry the version of the
        // binary that produced it -- `rivet validate` returns FAIL under 0.19.0
        // and PASS under 0.32.0 on the same tree. spar exposed its version
        // NOWHERE: not here, not in --help, not in any subcommand.
        //
        // stdout, not stderr: this is the requested output, so it must survive
        // `spar --version > file` and be pipeable into an evidence record.
        "--version" | "-V" | "version" => {
            println!("spar {}", env!("CARGO_PKG_VERSION"));
            process::exit(0);
        }
        other => {
            eprintln!("Unknown command: {other}");
            print_usage();
            // Exit 2, not 1 (#422): one failure, one exit code across the
            // toolchain, and ordeal already uses 2.
            //
            // Until v0.48.0 `spar moves verify` also returned 2 for a FINDING
            // (overlay diagnostics), so 2 did not mean "usage error"
            // binary-wide. It now returns 3 for that finding (moves.rs
            // `exit_code_for`), one code per failure kind, so 2 is a usage
            // error everywhere. NOT claimed: that every other argument error
            // is 2. Under `moves`, a missing value, a missing `--root` or a
            // name that does not resolve still exits 1.
            process::exit(2);
        }
    }
}

/// A subcommand entry point. Every command takes the argv tail; `lsp` is
/// wrapped rather than special-cased, so the table stays uniform.
type CmdFn = fn(&[String]);

/// `spar lsp [--stdio]`.
///
/// #508: this used to ignore its arguments, so `spar lsp --typo` started the
/// server and exited 0. Arguments are checked BEFORE the server reads stdin.
/// `--stdio` is accepted because vscode-languageclient appends it to an
/// executable server's args under `TransportKind.stdio`, which is how the
/// VS Code extension launches spar.
fn cmd_lsp_argv(args: &[String]) {
    let usage = || eprintln!("Usage: spar lsp [--stdio]");
    for arg in args {
        match arg.as_str() {
            "--stdio" => {}
            s if s.starts_with('-') => {
                eprintln!("Unknown option: {s}");
                usage();
                process::exit(2);
            }
            s => {
                eprintln!("Unexpected argument: {s}");
                usage();
                process::exit(2);
            }
        }
    }
    cmd_lsp();
}

/// Every subcommand spar dispatches, with the one-line description `--help`
/// prints. THE list — see the note in `main`.
///
/// `version`, `help` and their flag spellings are deliberately absent: they are
/// not subcommands over a model, they short-circuit before this table, and
/// listing them under `Commands:` would imply `spar version <file>`. `--help`
/// documents them in its own line instead.
/// Commands that print their own, fuller `--help` (#508).
const SELF_HELP: &[&str] = &["moves", "dbc", "mcp"];

const COMMANDS: &[(&str, &str, CmdFn)] = &[
    (
        "parse",
        "Parse AADL file(s) and report diagnostics",
        cmd_parse,
    ),
    (
        "items",
        "Show item tree (declarations) for file(s)",
        cmd_items,
    ),
    (
        "instance",
        "Instantiate a root system implementation",
        cmd_instance,
    ),
    (
        "analyze",
        "Run analyses on an instantiated system model",
        cmd_analyze,
    ),
    (
        "allocate",
        "Allocate threads to processors via bin-packing",
        cmd_allocate,
    ),
    (
        "diff",
        "Compare two model versions and report changes",
        cmd_diff,
    ),
    (
        "modes",
        "Mode reachability analysis and SMV/DOT export",
        cmd_modes,
    ),
    (
        "emit",
        "Emit a Mermaid diagram, target constants module, linker memory map, or architecture.v1 document",
        cmd_emit,
    ),
    (
        "render",
        "Render architecture SVG from an instantiated system",
        cmd_render,
    ),
    (
        "verify",
        "Verify requirements against analysis results",
        cmd_verify,
    ),
    (
        "codegen",
        "Generate code from an instantiated system model",
        cmd_codegen,
    ),
    (
        "sysml2",
        "Parse SysML v2 / KerML, or lower it to AADL",
        cmd_sysml2,
    ),
    (
        "extract",
        "Extract SysML v2 requirements to rivet YAML",
        cmd_sysml2_extract,
    ),
    (
        "generate",
        "Generate SysML v2 from rivet YAML (--from-rivet)",
        cmd_sysml2_generate,
    ),
    (
        "dbc",
        "Ingest a CAN .dbc file and emit AADL (bus, devices, frames, message flows)",
        cmd_dbc,
    ),
    (
        "moves",
        "Hypothetical-rebinding oracle (verify a move under the migration overlay)",
        moves::cmd_moves_dispatch,
    ),
    (
        "insight",
        "Discrepancy assistant: compare CTF traces to Expected_BCET/WCET/Mean",
        insight::cmd_insight,
    ),
    (
        "lsp",
        "Start Language Server Protocol server (stdin/stdout)",
        cmd_lsp_argv,
    ),
    (
        "mcp",
        "Start MCP server (read-only verification oracles for AI agent integration)",
        cmd_mcp,
    ),
];

fn print_usage() {
    // Version first, as ordeal does (#422). Someone pasting a help dump into a
    // bug report then carries the version with it whether or not they thought
    // to run `--version`.
    eprintln!("spar {}", env!("CARGO_PKG_VERSION"));
    eprintln!("Usage: spar <command> [options] <file...>");
    eprintln!();
    eprintln!("Commands:");
    // Generated from COMMANDS, padded to the longest name, so a new subcommand
    // appears here the moment it dispatches and the column never drifts.
    // Widest of the command names AND the two flag spellings below, so the
    // description column is one column for the whole block.
    let width = COMMANDS
        .iter()
        .map(|(n, _, _)| n.len())
        .chain(["--version".len()])
        .max()
        .unwrap_or(0);
    for (name, help, _) in COMMANDS {
        eprintln!("  {name:<width$}  {help}");
    }
    eprintln!();
    eprintln!("  {:<width$}  Print the version and exit", "--version");
    eprintln!("  {:<width$}  Print this help and exit", "--help");
    eprintln!();
    eprintln!("Options:");
    eprintln!(
        "  --max-instances <n>  with any command that takes --root: refuse a model that expands \
         to more than n instances (default {})",
        spar_hir_def::instance::DEFAULT_MAX_INSTANCES
    );
    eprintln!("  parse    [--tree] <file...>");
    eprintln!("  items    [--format text|json] <file...>");
    eprintln!("  instance --root Package::Type.Impl [--format text|json] [--analyze] <file...>");
    eprintln!(
        "  instance --root Package::Type.Impl --explain <instance.path> [--property Set::Name] \
         [--format text|json] <file...>\n\
         \t\t  each property value of one instance, where it came from, and what its references resolve to"
    );
    eprintln!(
        "  analyze  --root Package::Type.Impl [--format text|json|sarif] [--per-som] [--pmoo] \
         [--allow <cat,...>] <file...>"
    );
    eprintln!(
        "  allocate --root Package::Type.Impl [--strategy ffd|bfd] [--format text|json] [--apply] <file...>"
    );
    eprintln!(
        "  diff     --root Package::Type.Impl [--base ref] [--head ref] [--old dir] [--new dir] [--format text|json|sarif] <file...>"
    );
    eprintln!("  modes    --root Package::Type.Impl [--format text|smv|dot] <file...>");
    eprintln!(
        "  emit     [--format mermaid|mermaid-class|mermaid-req|constants|linker|architecture-v1|zwinger-profile] \
         [--root Package::Type.Impl] [--category <cat,...>] \
         [--max-depth N] [--no-connections] [--generated-at T] [--commit SHA] [--session PATH] \
         [-o output] [<file...>]\n\
         \n\
         \t\t  mermaid       flowchart TD (default)\n\
         \t\t  mermaid-class classDiagram of component types\n\
         \t\t  mermaid-req   requirementDiagram from artifacts/requirements.yaml\n\
         \t\t  constants     Rust constants module (memory/peripheral base addresses + sizes)\n\
         \t\t  linker        GNU-ld MEMORY block / rust-embedded memory.x from memory components\n\
         \t\t  architecture-v1 warte architecture.v1 JSON from PE_Arch properties\n\
         \t\t  zwinger-profile zwinger profile name + network YAML for --session, from Zwinger_Profile"
    );
    eprintln!("  render   --root Package::Type.Impl [-o output.svg] <file...>");
    eprintln!(
        "  verify   --root Package::Type.Impl [--format text|json] requirements.toml <file...>"
    );
    eprintln!(
        "\t\t  exit 0 only if every requirement and assertion passes; NOT CHECKED is no pass: exit 1"
    );
    eprintln!(
        "  codegen  --root Package::Type.Impl [--output dir] [--format rust|wit|both] [--verify all|build|test|proof] [--rivet] [--dry-run] <file...>"
    );
    eprintln!(
        "  moves    verify --root Package::Type.Impl --component <fqn> --to <processor> [--format text|json] <file...>"
    );
    eprintln!(
        "  moves    enumerate --root Package::Type.Impl --component <fqn> [--target-filter <s>] [--format text|json] <file...>"
    );
    eprintln!(
        "  insight  verify-trace --root Package::Type.Impl --trace trace.ctf [--format text|json] <file...>"
    );
}

fn cmd_lsp() {
    lsp::run_lsp_server();
}

/// `spar mcp serve` — start the spar-mcp stdio JSON-RPC server.
///
/// The actual server lives in the sibling `spar-mcp` crate. To avoid a
/// Cargo cycle (spar -> spar-mcp -> spar-cli (lib) -> spar binary), we
/// exec the standalone `spar-mcp` binary that ships alongside `spar`.
/// We resolve it via:
///
/// 1. `$SPAR_MCP_BIN` if set;
/// 2. a sibling of the current executable (`<dir>/spar-mcp[.exe]`);
/// 3. the host `$PATH`.
fn cmd_mcp(args: &[String]) {
    let usage = || {
        eprintln!("Usage: spar mcp serve");
        eprintln!();
        eprintln!("Subcommands:");
        eprintln!(
            "  serve   Start the MCP stdio JSON-RPC server (read-only / idempotent oracle tools)"
        );
    };

    let sub = match args.first().map(String::as_str) {
        None | Some("--help") | Some("-h") => {
            usage();
            process::exit(if args.is_empty() { 1 } else { 0 });
        }
        Some("serve") => "serve",
        // #508: an unknown option or subcommand is a usage error (2), as on
        // every other command.
        Some(s) if s.starts_with('-') => {
            eprintln!("Unknown option: {s}");
            usage();
            process::exit(2);
        }
        Some(other) => {
            eprintln!("Unknown mcp subcommand: {other}");
            usage();
            process::exit(2);
        }
    };

    // `serve` takes no options, and spar-mcp reads none: reject them here,
    // before the server starts reading stdin.
    if let Some(s) = args.get(1) {
        if s.starts_with('-') {
            eprintln!("Unknown option: {s}");
        } else {
            eprintln!("Unexpected argument: {s}");
        }
        usage();
        process::exit(2);
    }

    if sub != "serve" {
        // Defensive: should be unreachable given the match above.
        usage();
        process::exit(1);
    }

    let bin = match locate_spar_mcp_binary() {
        Some(p) => p,
        None => {
            eprintln!(
                "spar-mcp binary not found (searched $SPAR_MCP_BIN, the directory of the \
                 current spar binary, and $PATH). Build the workspace with `cargo build -p \
                 spar-mcp` and re-run."
            );
            process::exit(1);
        }
    };

    // Replace the current process so stdio is shared 1:1 with the
    // child — no buffering layer between the JSON-RPC client and the
    // server loop.
    let err = std::process::Command::new(&bin).args(&args[1..]).status();
    match err {
        Ok(status) => process::exit(status.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("failed to execute {}: {e}", bin.display());
            process::exit(1);
        }
    }
}

/// Locate the `spar-mcp` binary on disk. See [`cmd_mcp`] for the
/// resolution order.
fn locate_spar_mcp_binary() -> Option<std::path::PathBuf> {
    if let Some(v) = std::env::var_os("SPAR_MCP_BIN") {
        let p = std::path::PathBuf::from(v);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(self_exe) = std::env::current_exe()
        && let Some(dir) = self_exe.parent()
    {
        for name in ["spar-mcp", "spar-mcp.exe"] {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            for name in ["spar-mcp", "spar-mcp.exe"] {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn cmd_parse(args: &[String]) {
    let mut show_tree = false;
    let mut files = Vec::new();

    for arg in args {
        match arg.as_str() {
            "--tree" => show_tree = true,
            s if s.starts_with('-') => {
                eprintln!("Unknown option: {s}");
                // #508: an unknown option is a usage error: exit 2, as the
                // top-level dispatcher does (#422).
                process::exit(2);
            }
            s => files.push(s.to_string()),
        }
    }

    if files.is_empty() {
        eprintln!("Missing file argument");
        process::exit(1);
    }

    let mut has_errors = false;
    for file_path in &files {
        let source = read_file(file_path);
        let parsed = spar_syntax::parse(&source);

        if show_tree {
            println!("=== {} ===", file_path);
            println!("{:#?}", parsed.syntax_node());
        }

        if parsed.ok() {
            eprintln!("{}: OK", file_path);
        } else {
            has_errors = true;
            for err in parsed.errors() {
                let (line, col) = spar_base_db::offset_to_line_col(&source, err.offset);
                eprintln!("{}:{}:{}: {}", file_path, line, col, err.msg);
            }
        }
    }

    if has_errors {
        process::exit(1);
    }
}

/// A connection end as AADL writes it: `sub.feature`, or `feature` for a
/// feature of the containing component, or `sub` for a bare subcomponent end.
/// A missing end prints as `?`.
fn end_text(
    subcomponent: Option<&spar_hir_def::name::Name>,
    feature: &spar_hir_def::name::Name,
) -> String {
    match subcomponent {
        // A bare subcomponent end (`bus access bu <-> a.ba`) has no feature.
        Some(s) if feature.as_str().is_empty() => s.to_string(),
        Some(s) => format!("{s}.{feature}"),
        None => feature.to_string(),
    }
}

fn cmd_items(args: &[String]) {
    let mut format = None;
    let mut file_args = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--format" => {
                i += 1;
                if i < args.len() {
                    format = Some(args[i].clone());
                } else {
                    eprintln!("--format requires a value (text|json)");
                    process::exit(1);
                }
            }
            s if s.starts_with('-') => {
                eprintln!("Unknown option: {s}");
                // #508: an unknown option is a usage error: exit 2, as the
                // top-level dispatcher does (#422).
                process::exit(2);
            }
            s => file_args.push(s.to_string()),
        }
        i += 1;
    }

    if file_args.is_empty() {
        eprintln!("Missing file argument(s)");
        process::exit(1);
    }

    if format.as_deref() == Some("json") {
        let sources: Vec<_> = file_args
            .iter()
            .map(|f| (f.clone(), read_file(f)))
            .collect();
        let hir_db = spar_hir::Database::from_aadl(&sources);
        let pkgs = hir_db.packages();
        println!("{}", serde_json::to_string_pretty(&pkgs).unwrap());
        return;
    }

    // Existing text output path
    let db = spar_hir_def::HirDefDatabase::default();
    for file_path in &file_args {
        let source = read_file(file_path);
        let sf = spar_base_db::SourceFile::new(&db, file_path.clone(), source);
        let tree = spar_hir_def::file_item_tree(&db, sf);

        println!("=== {} ===", file_path);

        for (_idx, pkg) in tree.packages.iter() {
            println!("  package {}", pkg.name);
            println!(
                "    with: {:?}",
                pkg.with_clauses
                    .iter()
                    .map(|n| n.as_str())
                    .collect::<Vec<_>>()
            );
            print_items("    public", &pkg.public_items, tree);
            print_items("    private", &pkg.private_items, tree);
        }

        for (_idx, ps) in tree.property_sets.iter() {
            println!("  property set {}", ps.name);
            for d in &ps.property_defs {
                println!("    property {}", d.name);
            }
            for c in &ps.property_constants {
                println!("    constant {}", c.name);
            }
        }
    }
}

fn print_items(
    prefix: &str,
    items: &[spar_hir_def::item_tree::ItemRef],
    tree: &spar_hir_def::ItemTree,
) {
    use spar_hir_def::item_tree::ItemRef;

    for item in items {
        match item {
            ItemRef::ComponentType(idx) => {
                let ct = &tree.component_types[*idx];
                println!("{}: {} type {}", prefix, ct.category, ct.name);
                for &fi in &ct.features {
                    let f = &tree.features[fi];
                    let dir = f.direction.map(|d| format!("{:?} ", d)).unwrap_or_default();
                    let cls = f
                        .classifier
                        .as_ref()
                        .map(|c| format!(" {}", c))
                        .unwrap_or_default();
                    println!(
                        "{}  feature {} : {}{:?}{}",
                        prefix, f.name, dir, f.kind, cls
                    );
                }
                for &fsi in &ct.flow_specs {
                    let fs = &tree.flow_specs[fsi];
                    println!("{}  flow {} : {:?}", prefix, fs.name, fs.kind);
                }
            }
            ItemRef::ComponentImpl(idx) => {
                let ci = &tree.component_impls[*idx];
                println!(
                    "{}: {} implementation {}.{}",
                    prefix, ci.category, ci.type_name, ci.impl_name
                );
                for &si in &ci.subcomponents {
                    let s = &tree.subcomponents[si];
                    let cls = s
                        .classifier
                        .as_ref()
                        .map(|c| format!(" {}", c))
                        .unwrap_or_default();
                    println!(
                        "{}  subcomponent {} : {}{}",
                        prefix, s.name, s.category, cls
                    );
                }
                for &coni in &ci.connections {
                    let c = &tree.connections[coni];
                    let arrow = if c.is_bidirectional { "<->" } else { "->" };
                    let end = |e: &Option<spar_hir_def::item_tree::ConnectedElementRef>| {
                        e.as_ref()
                            .map_or_else(|| "?".to_string(), |e| e.to_string())
                    };
                    println!(
                        "{}  connection {} : {:?} {} {} {}",
                        prefix,
                        c.name,
                        c.kind,
                        end(&c.src),
                        arrow,
                        end(&c.dst)
                    );
                }
            }
            ItemRef::FeatureGroupType(idx) => {
                let fgt = &tree.feature_group_types[*idx];
                println!("{}: feature group type {}", prefix, fgt.name);
            }
            ItemRef::PropertySet(idx) => {
                let ps = &tree.property_sets[*idx];
                println!("{}: property set {}", prefix, ps.name);
            }
            ItemRef::AnnexLibrary => {
                println!("{}: annex library", prefix);
            }
        }
    }
}

fn cmd_instance(args: &[String]) {
    let mut root = None;
    let mut files = Vec::new();
    let mut run_analysis = false;
    let mut format = None;
    // REQ-AADL-PROPERTY-PROVENANCE-001: `--explain <path>` prints the
    // property values of ONE instance and where each came from, instead of
    // the instance tree; `--property` narrows it to one property.
    let mut explain: Option<String> = None;
    let mut explain_property: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                if i < args.len() {
                    root = Some(args[i].clone());
                } else {
                    eprintln!("--root requires a value (Package::Type.Impl)");
                    process::exit(1);
                }
            }
            "--format" => {
                i += 1;
                if i < args.len() {
                    format = Some(args[i].clone());
                } else {
                    eprintln!("--format requires a value (text|json)");
                    process::exit(1);
                }
            }
            "--analyze" => {
                run_analysis = true;
            }
            "--explain" => {
                i += 1;
                if i < args.len() {
                    explain = Some(args[i].clone());
                } else {
                    eprintln!("--explain requires an instance path (e.g. sub.app.t)");
                    process::exit(2);
                }
            }
            "--property" => {
                i += 1;
                if i < args.len() {
                    explain_property = Some(args[i].clone());
                } else {
                    eprintln!("--property requires a property name (Set::Name)");
                    process::exit(2);
                }
            }
            s if s.starts_with('-') => {
                eprintln!("Unknown option: {s}");
                // #508: an unknown option is a usage error: exit 2, as the
                // top-level dispatcher does (#422).
                process::exit(2);
            }
            s => files.push(s.to_string()),
        }
        i += 1;
    }

    let root = root.unwrap_or_else(|| {
        eprintln!("--root Package::Type.Impl is required");
        process::exit(1);
    });
    if explain_property.is_some() && explain.is_none() {
        eprintln!("--property is only meaningful with --explain <instance.path>");
        process::exit(2);
    }
    if explain.is_some() && run_analysis {
        eprintln!("--explain and --analyze are separate queries; pass one");
        process::exit(2);
    }

    // Resolve the root BEFORE choosing an output path (#417).
    //
    // Guarding only the JSON path was not enough: the human-readable path built
    // its own GlobalScope and called SystemInstance::instantiate directly, so
    // `spar instance --root Totally::Bogus.Impl` still printed
    // "Instance model: Totally::Bogus. / 1 component instances" and exited 0.
    // It warned on stderr, which is better than the JSON path's silence, but a
    // caller checking the exit code still saw success. Fixing one path and not
    // the other would have fixed the instance and left the class.
    //
    // #552: refuse a model that does not parse BEFORE anything is built, so no
    // format, `--analyze` or `--explain` can print an instance of a tree the
    // parser rejected (a feature named `out` used to vanish and exit 0).
    let sources = load_sources_or_exit("instance", &files);
    let hir_db = spar_hir::Database::from_aadl(&sources);
    let instance = hir_db.try_instantiate(&root, spar_cli::load::max_instances());
    let Some(instance) = instance.unwrap_or_else(|e| die_too_many_instances(e)) else {
        die_unresolvable_root(&root, &hir_db);
    };

    // Build the HIR-def instance used for analysis and the text hierarchy.
    // Needed whenever `--analyze` is set (in EVERY format) and for the text
    // tree, so it is built unconditionally here rather than only on the text
    // path as before.
    let (pkg_name, type_name, impl_name) = parse_root_ref(&root);

    let db = spar_hir_def::HirDefDatabase::default();
    let mut trees = Vec::new();

    for (file_path, source) in &sources {
        let sf = spar_base_db::SourceFile::new(&db, file_path.clone(), source.clone());
        trees.push(spar_hir_def::file_item_tree(&db, sf));
    }

    let scope = spar_hir_def::GlobalScope::from_trees(trees);

    let inst = instantiate_to_report(
        &scope,
        &spar_hir_def::Name::new(&pkg_name),
        &spar_hir_def::Name::new(&type_name),
        &spar_hir_def::Name::new(&impl_name),
    );

    if let Some(path) = explain {
        let json_out = match format.as_deref() {
            None | Some("text") => false,
            Some("json") => true,
            Some(other) => {
                eprintln!("Unknown --format: {other} (expected text|json)");
                process::exit(1);
            }
        };
        // An unknown path is an error, never an empty explanation (#417).
        let Some(comp) = explain::resolve_instance_path(&inst, &path) else {
            eprintln!(
                "error: no component instance at '{path}' under {}",
                inst.component(inst.root).name
            );
            eprintln!("       give a path from the root, e.g. sub.app.t or Top.impl/sub/app/t");
            process::exit(1);
        };
        let code = explain::run(&inst, comp, explain_property.as_deref(), json_out);
        exit_if_incomplete(&inst);
        process::exit(code);
    }

    // #472: run the analysis ONCE when `--analyze` is set, regardless of format,
    // and compute the verdict here before any format dispatch, so text and json
    // return the same exit code for the same model. Previously the JSON arm
    // `return`ed before the analyze block, so `spar instance --format json
    // --analyze` never ran the analysis, silently dropped `--analyze`, and
    // exited 0 on a model whose analysis emits Error. Same class as #469
    // (fixed for `analyze` in #471): "fixing one path and not the other would
    // have fixed the instance and left the class" (#417).
    let diagnostics = if run_analysis {
        run_all_analyses(&inst)
    } else {
        Vec::new()
    };
    let has_errors = diagnostics
        .iter()
        .any(|d| d.severity == spar_analysis::Severity::Error);

    match format.as_deref() {
        Some("json") => {
            if run_analysis {
                // Instance tree PLUS analysis diagnostics, so the structured
                // arm actually carries the `--analyze` result.
                let output = InstanceAnalyzeJsonOutput {
                    schema_version: JSON_SCHEMA_VERSION,
                    instance: instance.to_serializable(),
                    diagnostics: diagnostics.clone(),
                };
                println!("{}", serde_json::to_string_pretty(&output).unwrap());
            } else {
                // The instance tree, as before #472, plus `schema_version` at
                // the top level (#673).
                let output = InstanceJsonOutput {
                    schema_version: JSON_SCHEMA_VERSION,
                    instance: instance.to_serializable(),
                };
                println!("{}", serde_json::to_string_pretty(&output).unwrap());
            }
        }
        None | Some("text") => {
            // Print instance hierarchy
            println!("Instance model: {}::{}.{}", pkg_name, type_name, impl_name);
            println!("{} component instances", inst.component_count());
            println!();
            print_instance_tree(&inst, inst.root, 0);

            eprint!("{}", spar_analysis::refusal::not_checked(&inst));

            // Render analysis diagnostics (the verdict is taken from
            // `has_errors` above; the shared gate below is the single source).
            if run_analysis {
                eprintln!();
                print_diagnostics(&diagnostics);
            }
        }
        Some(other) => {
            // #472/#469: an unrecognised --format must FAIL, not silently fall
            // through to the text renderer and exit 0 (a typo'd `--format jsonn`
            // would otherwise print text and a clean model would exit 0). Exit
            // 1, matching every other argument error in this command.
            eprintln!("Unknown --format: {other} (expected text|json)");
            process::exit(1);
        }
    }

    // The single, shared verdict gate (#472): one model, one exit code, in
    // every format. A model carrying Error diagnostics exits non-zero whether
    // it was rendered as text or json.
    exit_if_incomplete(&inst);
    if has_errors {
        process::exit(1);
    }
}

fn cmd_analyze(args: &[String]) {
    let mut root = None;
    let mut files = Vec::new();
    let mut format = None;
    let mut per_som = false;
    // v0.9.2: `--allow <category>` (comma-separated) demotes specific
    // analysis findings from Error to Warning. Today the only recognised
    // category is `arinc-partition-isolation`: data shared by access
    // connections across ARINC 653 partitions is an Error (a port
    // connection across partitions is the approved channel and is not
    // reported, #504); legitimate IMA bypasses can opt out here.
    let mut allow_categories: Vec<String> = Vec::new();
    // v0.9.3 NC tightness #2: opt-in PMOO/LUDB analysis path for the
    // WCTT pass. When `--pmoo` is set we enable Pay-Multiplexing-Only-
    // Once / Bisti-LUDB linear-program bounds for tree-shaped flows
    // (one tagged + ≥ 2 contiguous-sub-path competing). Bound is
    // 30-60% tighter on the canonical zonal/automotive pattern; falls
    // back to SFA on LP infeasibility. Default off → byte-identical
    // to v0.9.2.
    let mut pmoo = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                if i < args.len() {
                    root = Some(args[i].clone());
                } else {
                    eprintln!("--root requires a value (Package::Type.Impl)");
                    process::exit(1);
                }
            }
            "--format" => {
                i += 1;
                if i < args.len() {
                    format = Some(args[i].clone());
                } else {
                    eprintln!("--format requires a value (text|json|sarif)");
                    process::exit(1);
                }
            }
            "--per-som" => {
                per_som = true;
            }
            "--pmoo" => {
                pmoo = true;
            }
            "--allow" => {
                i += 1;
                if i < args.len() {
                    for cat in args[i].split(',') {
                        let c = cat.trim();
                        if !c.is_empty() {
                            allow_categories.push(c.to_string());
                        }
                    }
                } else {
                    eprintln!("--allow requires a value (comma-separated category names)");
                    process::exit(1);
                }
            }
            s if s.starts_with('-') => {
                eprintln!("Unknown option: {s}");
                // #508: an unknown option is a usage error: exit 2, as the
                // top-level dispatcher does (#422).
                process::exit(2);
            }
            s => files.push(s.to_string()),
        }
        i += 1;
    }

    let root = root.unwrap_or_else(|| {
        eprintln!("--root Package::Type.Impl is required");
        process::exit(1);
    });

    if files.is_empty() {
        eprintln!("Missing file argument(s)");
        process::exit(1);
    }

    // Parse root reference: Package::Type.Impl
    let (pkg_name, type_name, impl_name) = parse_root_ref(&root);

    // Parse all files and build item trees
    let db = spar_hir_def::HirDefDatabase::default();
    let mut trees = Vec::new();

    for (file_path, source) in load_sources_or_exit("analyze", &files) {
        let sf = spar_base_db::SourceFile::new(&db, file_path, source);
        trees.push(spar_hir_def::file_item_tree(&db, sf));
    }

    // Build global scope and run ItemTree-level checks
    let scope = spar_hir_def::GlobalScope::from_trees(trees.clone());
    let mut diagnostics = Vec::new();

    // Run declarative model checks on each ItemTree
    for tree in &trees {
        diagnostics.extend(spar_analysis::naming_rules::check_naming_rules(tree));
        diagnostics.extend(spar_analysis::category_check::check_category_rules(tree));
        diagnostics.extend(spar_analysis::extends_rules::check_extends_rules(tree));
        diagnostics.extend(spar_analysis::property_rules::check_duplicate_associations(
            tree,
        ));
        diagnostics.extend(spar_analysis::property_set_refs::check_property_set_refs(
            tree, &scope,
        ));
    }

    // Instantiate root system
    let inst = instantiate_to_report(
        &scope,
        &spar_hir_def::Name::new(&pkg_name),
        &spar_hir_def::Name::new(&type_name),
        &spar_hir_def::Name::new(&impl_name),
    );

    eprintln!(
        "Instantiated {}::{}.{} ({} components)",
        pkg_name,
        type_name,
        impl_name,
        inst.component_count()
    );
    eprintln!();

    // Run instance-level analyses
    if per_som {
        diagnostics.extend(run_all_analyses_per_som_with_pmoo(&inst, pmoo));
    } else {
        diagnostics.extend(run_all_analyses_with_pmoo(&inst, pmoo));
    }

    // Apply --allow demotions before format dispatch so JSON / SARIF
    // output also reflects the user's policy choices.
    apply_allow_categories(&mut diagnostics, &allow_categories);

    // #469: the exit code is a property of the analysis RESULT, not of how the
    // result is rendered. Compute the verdict ONCE, here, before any format
    // dispatch, so text / json / sarif all return the same code for the same
    // model. Previously the json and sarif arms `return`ed before the error
    // gate that only the text arm ran, so `spar analyze --format sarif` (the
    // SARIF path README advertises for CI, and the json form rivet shells out
    // to) exited 0 on a model whose own emitted document carried Error
    // diagnostics — a caller checking the exit code read an erroring model as
    // analysed-clean.
    let has_errors = diagnostics
        .iter()
        .any(|d| d.severity == spar_analysis::Severity::Error);

    match format.as_deref() {
        Some("json") => {
            // Build HIR database for package data
            let sources: Vec<_> = files.iter().map(|f| (f.clone(), read_file(f))).collect();
            let hir_db = spar_hir::Database::from_aadl(&sources);
            let instance = hir_db.try_instantiate(&root, spar_cli::load::max_instances());
            let Some(instance) = instance.unwrap_or_else(|e| die_too_many_instances(e)) else {
                die_unresolvable_root(&root, &hir_db);
            };
            let instance_tree = Some(instance.to_serializable());
            let output = AnalyzeJsonOutput {
                schema_version: JSON_SCHEMA_VERSION,
                root: root.clone(),
                packages: hir_db.packages(),
                instance: instance_tree,
                diagnostics: diagnostics.clone(),
            };
            println!("{}", serde_json::to_string_pretty(&output).unwrap());
        }
        Some("sarif") => {
            let sarif_output = sarif::to_sarif(&diagnostics, &files);
            println!("{}", serde_json::to_string_pretty(&sarif_output).unwrap());
        }
        None | Some("text") => {
            if diagnostics.is_empty() {
                eprintln!("No diagnostics. Model is clean.");
            } else {
                // The verdict is taken from `has_errors` above, not from this
                // return value: the exit gate below is the single source.
                print_diagnostics(&diagnostics);
            }
        }
        Some(other) => {
            // #469: an unrecognised --format must FAIL, not silently fall
            // through to the text renderer and exit 0 (a typo'd `--format jsonn`
            // would otherwise print text and a clean model would exit 0). Exit 1,
            // matching every other argument error in this command.
            eprintln!("Unknown --format: {other} (expected text|json|sarif)");
            process::exit(1);
        }
    }

    // The single, shared verdict gate (#469): one model, one exit code, in
    // every format. A model carrying Error diagnostics exits non-zero whether
    // it was rendered as text, json or sarif.
    if has_errors {
        process::exit(1);
    }
}

fn cmd_allocate(args: &[String]) {
    let mut root = None;
    let mut strategy = None;
    let mut format = None;
    let mut apply = false;
    let mut files = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                if i < args.len() {
                    root = Some(args[i].clone());
                } else {
                    eprintln!("--root requires a value (Package::Type.Impl)");
                    process::exit(1);
                }
            }
            "--strategy" => {
                i += 1;
                if i < args.len() {
                    strategy = Some(args[i].clone());
                } else {
                    eprintln!("--strategy requires a value (ffd|bfd)");
                    process::exit(1);
                }
            }
            "--format" => {
                i += 1;
                if i < args.len() {
                    format = Some(args[i].clone());
                } else {
                    eprintln!("--format requires a value (text|json)");
                    process::exit(1);
                }
            }
            "--apply" => {
                apply = true;
            }
            s if s.starts_with('-') => {
                eprintln!("Unknown option: {s}");
                // #508: an unknown option is a usage error: exit 2, as the
                // top-level dispatcher does (#422).
                process::exit(2);
            }
            s => files.push(s.to_string()),
        }
        i += 1;
    }

    let root = root.unwrap_or_else(|| {
        eprintln!("--root Package::Type.Impl is required");
        process::exit(1);
    });

    if files.is_empty() {
        eprintln!("Missing file argument(s)");
        process::exit(1);
    }

    // Parse root reference: Package::Type.Impl
    let (pkg_name, type_name, impl_name) = parse_root_ref(&root);

    // Parse all files and build item trees
    let db = spar_hir_def::HirDefDatabase::default();
    let mut trees = Vec::new();

    for (file_path, source) in load_sources_or_exit("allocate", &files) {
        let sf = spar_base_db::SourceFile::new(&db, file_path, source);
        trees.push(spar_hir_def::file_item_tree(&db, sf));
    }

    // Build global scope and instantiate
    let scope = spar_hir_def::GlobalScope::from_trees(trees);
    let inst = instantiate_or_exit(
        "allocate",
        &scope,
        &spar_hir_def::Name::new(&pkg_name),
        &spar_hir_def::Name::new(&type_name),
        &spar_hir_def::Name::new(&impl_name),
    );

    eprintln!(
        "Instantiated {}::{}.{} ({} components)",
        pkg_name,
        type_name,
        impl_name,
        inst.component_count()
    );

    // Extract constraints
    let constraints = spar_solver::constraints::ModelConstraints::from_instance(&inst);

    if !constraints.warnings.is_empty() {
        for w in &constraints.warnings {
            eprintln!("warning: {}", w);
        }
        eprintln!();
    }

    // Run allocator
    let result = match strategy.as_deref() {
        Some("bfd") => spar_solver::allocate::Allocator::bfd(&constraints),
        Some("ffd") | None => spar_solver::allocate::Allocator::ffd(&constraints),
        Some(other) => {
            eprintln!("Unknown strategy: {other} (expected ffd or bfd)");
            process::exit(1);
        }
    };

    // Print warnings from allocation
    for w in &result.warnings {
        eprintln!("warning: {}", w);
    }

    // Output results
    match format.as_deref() {
        Some("json") => {
            println!("{}", serde_json::to_string_pretty(&result).unwrap());
        }
        _ => {
            // Text table output
            if result.bindings.is_empty() && result.unallocated.is_empty() {
                eprintln!("No threads to allocate.");
            } else {
                println!("{:<30} {:<20} {:>12}", "Thread", "Processor", "Utilization");
                println!("{}", "-".repeat(64));
                for binding in &result.bindings {
                    println!(
                        "{:<30} {:<20} {:>11.4}",
                        binding.thread, binding.processor, binding.utilization
                    );
                }
                if !result.unallocated.is_empty() {
                    println!();
                    println!("Unallocated threads:");
                    for name in &result.unallocated {
                        println!("  {}", name);
                    }
                }
                println!();
                println!("Per-processor utilization:");
                for (name, util) in &result.per_processor_utilization {
                    let bar_len = (*util * 40.0) as usize;
                    let bar: String = "#".repeat(bar_len);
                    println!("  {:<20} {:>6.1}% [{}]", name, util * 100.0, bar);
                }
            }
        }
    }

    // Impact analysis
    let impact = result.impact(&constraints);
    match format.as_deref() {
        Some("json") => {
            // Impact already included if we serialize the full result
        }
        _ => {
            println!();
            println!("Impact analysis:");
            for pi in &impact.processor_utilization {
                let status = if pi.feasible { "OK" } else { "OVERLOADED" };
                println!(
                    "  {:<20} {:>6.1}% util, RMA bound {:>5.1}%, {} threads [{}]",
                    pi.name,
                    pi.utilization * 100.0,
                    pi.rma_bound * 100.0,
                    pi.thread_count,
                    status,
                );
            }
            if !impact.deadline_violations.is_empty() {
                println!();
                println!("Deadline violations:");
                for v in &impact.deadline_violations {
                    println!("  {}", v);
                }
            }
            println!();
            if impact.schedulable {
                println!("Result: \x1b[1;32mSCHEDULABLE\x1b[0m");
            } else {
                println!("Result: \x1b[1;31mNOT SCHEDULABLE\x1b[0m");
            }
        }
    }

    // Apply source rewrites if requested
    if apply {
        if !result.unallocated.is_empty() {
            eprintln!(
                "warning: {} thread(s) could not be allocated; skipping --apply for those",
                result.unallocated.len()
            );
        }

        // Group bindings by source file: we need to figure out which file
        // contains which component implementation. For simplicity, we try
        // each file for each binding edit.
        let mut edits_applied = 0;

        // Detect hierarchical models: if any thread is nested more than one
        // level below the root (i.e., its parent's parent exists), bindings
        // placed on the root implementation may be incorrect.
        let is_hierarchical = constraints.threads.iter().any(|t| {
            let comp = inst.component(t.idx);
            if let Some(parent_idx) = comp.parent {
                inst.component(parent_idx).parent.is_some()
            } else {
                false
            }
        });
        if is_hierarchical {
            eprintln!(
                "warning: --apply places all bindings on the root implementation \
                 ({}.{}). For hierarchical models, manual placement may be needed.",
                type_name, impl_name,
            );
        }

        // Build edits from bindings (only new ones, not pre-existing)
        let binding_edits: Vec<refactor::BindingEdit> = result
            .bindings
            .iter()
            .filter(|b| {
                // Only apply edits for threads that were NOT pre-bound
                constraints
                    .threads
                    .iter()
                    .find(|t| t.name == b.thread)
                    .map(|t| t.current_binding.is_none())
                    .unwrap_or(false)
            })
            .map(|b| {
                // The component_impl is the parent of the thread in the instance hierarchy.
                // For now, use the root implementation since bindings are typically set there.
                let impl_ref = format!("{}.{}", type_name, impl_name);
                refactor::BindingEdit {
                    component_impl: impl_ref,
                    property: "Deployment_Properties::Actual_Processor_Binding".to_string(),
                    value: format!("(reference ({})) applies to {}", b.processor, b.thread),
                }
            })
            .collect();

        for edit in &binding_edits {
            let mut applied = false;
            for file_path in &files {
                let source = read_file(file_path);
                match refactor::apply_binding_edit(&source, edit) {
                    Ok(new_source) => {
                        fs::write(file_path, &new_source).unwrap_or_else(|e| {
                            eprintln!("Cannot write {}: {}", file_path, e);
                            process::exit(1);
                        });
                        eprintln!(
                            "Applied: {} => {} (in {})",
                            edit.property, edit.value, file_path
                        );
                        edits_applied += 1;
                        applied = true;
                        break;
                    }
                    Err(_) => continue, // Try next file
                }
            }
            if !applied {
                eprintln!(
                    "warning: could not apply binding edit for {} in any source file",
                    edit.value
                );
            }
        }

        eprintln!("{} binding edit(s) applied.", edits_applied);
    }

    // Exit with non-zero if there are unallocated threads
    if !result.unallocated.is_empty() {
        process::exit(1);
    }
}

fn cmd_diff(args: &[String]) {
    let mut root = None;
    let mut base_ref = None;
    let mut head_ref = None;
    let mut old_dir = None;
    let mut new_dir = None;
    let mut format = None;
    let mut files = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                if i < args.len() {
                    root = Some(args[i].clone());
                } else {
                    eprintln!("--root requires a value (Package::Type.Impl)");
                    process::exit(1);
                }
            }
            "--base" => {
                i += 1;
                if i < args.len() {
                    base_ref = Some(args[i].clone());
                } else {
                    eprintln!("--base requires a git ref");
                    process::exit(1);
                }
            }
            "--head" => {
                i += 1;
                if i < args.len() {
                    head_ref = Some(args[i].clone());
                } else {
                    eprintln!("--head requires a git ref");
                    process::exit(1);
                }
            }
            "--old" => {
                i += 1;
                if i < args.len() {
                    old_dir = Some(args[i].clone());
                } else {
                    eprintln!("--old requires a directory path");
                    process::exit(1);
                }
            }
            "--new" => {
                i += 1;
                if i < args.len() {
                    new_dir = Some(args[i].clone());
                } else {
                    eprintln!("--new requires a directory path");
                    process::exit(1);
                }
            }
            "--format" => {
                i += 1;
                if i < args.len() {
                    format = Some(args[i].clone());
                } else {
                    eprintln!("--format requires a value (text|json|sarif)");
                    process::exit(1);
                }
            }
            s if s.starts_with('-') => {
                eprintln!("Unknown option: {s}");
                // #508: an unknown option is a usage error: exit 2, as the
                // top-level dispatcher does (#422).
                process::exit(2);
            }
            s => files.push(s.to_string()),
        }
        i += 1;
    }

    let root = root.unwrap_or_else(|| {
        eprintln!("--root Package::Type.Impl is required");
        process::exit(1);
    });

    // Resolve base and head sources
    let (base_sources, head_sources) = if old_dir.is_some() || new_dir.is_some() {
        // Directory-based comparison
        let old = old_dir.unwrap_or_else(|| {
            eprintln!("--old requires --new (or use --base/--head for git refs)");
            process::exit(1);
        });
        let new = new_dir.unwrap_or_else(|| {
            eprintln!("--new requires --old (or use --base/--head for git refs)");
            process::exit(1);
        });
        (
            diff::resolve_dir_sources(&old),
            diff::resolve_dir_sources(&new),
        )
    } else if base_ref.is_some() {
        // Git ref-based comparison
        if files.is_empty() {
            eprintln!("Missing .aadl file argument(s)");
            process::exit(1);
        }
        let base = base_ref.unwrap();
        let head = head_ref.unwrap_or_else(|| "HEAD".to_string());
        (
            diff::resolve_git_sources(&base, &files),
            diff::resolve_git_sources(&head, &files),
        )
    } else {
        eprintln!("Either --base/--head (git refs) or --old/--new (directories) is required");
        process::exit(1);
    };

    // #552: both sides must parse. `build_model` used to print the errors as a
    // raw byte offset (`m.aadl:93:`) and carry on, so a base or head that
    // `spar parse` rejected was diffed with its broken declarations missing,
    // and the comparison exited 0.
    refuse_parse_errors("diff", &base_sources.files);
    refuse_parse_errors("diff", &head_sources.files);

    eprintln!("Building base model...");
    let (base_inst, base_diags) = diff::build_model("compare with the base", &base_sources, &root);
    eprintln!(
        "  Base: {} components, {} diagnostics",
        base_inst.component_count(),
        base_diags.len()
    );

    eprintln!("Building head model...");
    let (head_inst, head_diags) = diff::build_model("compare with the head", &head_sources, &root);
    eprintln!(
        "  Head: {} components, {} diagnostics",
        head_inst.component_count(),
        head_diags.len()
    );

    // Compare
    let structural = diff::compare_structure(&base_inst, &head_inst);
    let (analysis_impact, regressions) = diff::compare_diagnostics(&base_diags, &head_diags);

    let result = diff::DiffResult {
        structural,
        analysis_impact,
        regressions,
    };

    // Output
    match format.as_deref() {
        Some("json") => {
            println!("{}", serde_json::to_string_pretty(&result).unwrap());
        }
        Some("sarif") => {
            let all_files: Vec<String> = base_sources
                .files
                .iter()
                .chain(head_sources.files.iter())
                .map(|(f, _)| f.clone())
                .collect();
            let sarif = diff::format_sarif(&result, &all_files);
            println!("{}", serde_json::to_string_pretty(&sarif).unwrap());
        }
        _ => {
            print!("{}", diff::format_text(&result));

            // Exit with non-zero if there are regressions
            if !result.regressions.is_empty() {
                eprintln!("\n{} regression(s) detected.", result.regressions.len());
                process::exit(1);
            }
        }
    }
}

fn cmd_modes(args: &[String]) {
    let mut root = None;
    let mut files = Vec::new();
    let mut format = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                if i < args.len() {
                    root = Some(args[i].clone());
                } else {
                    eprintln!("--root requires a value (Package::Type.Impl)");
                    process::exit(1);
                }
            }
            "--format" => {
                i += 1;
                if i < args.len() {
                    format = Some(args[i].clone());
                } else {
                    eprintln!("--format requires a value (text|smv|dot)");
                    process::exit(1);
                }
            }
            s if s.starts_with('-') => {
                eprintln!("Unknown option: {s}");
                // #508: an unknown option is a usage error: exit 2, as the
                // top-level dispatcher does (#422).
                process::exit(2);
            }
            s => files.push(s.to_string()),
        }
        i += 1;
    }

    let root = root.unwrap_or_else(|| {
        eprintln!("--root Package::Type.Impl is required");
        process::exit(1);
    });

    if files.is_empty() {
        eprintln!("Missing file argument(s)");
        process::exit(1);
    }

    let (pkg_name, type_name, impl_name) = parse_root_ref(&root);

    let db = spar_hir_def::HirDefDatabase::default();
    let mut trees = Vec::new();

    for (file_path, source) in load_sources_or_exit("modes", &files) {
        let sf = spar_base_db::SourceFile::new(&db, file_path, source);
        trees.push(spar_hir_def::file_item_tree(&db, sf));
    }

    let scope = spar_hir_def::GlobalScope::from_trees(trees);
    let inst = instantiate_or_exit(
        "show the modes",
        &scope,
        &spar_hir_def::Name::new(&pkg_name),
        &spar_hir_def::Name::new(&type_name),
        &spar_hir_def::Name::new(&impl_name),
    );

    match format.as_deref() {
        Some("smv") => {
            print!("{}", spar_analysis::mode_reachability::export_smv(&inst));
        }
        Some("dot") => {
            print!("{}", spar_analysis::mode_reachability::export_dot(&inst));
        }
        _ => {
            // Text output: show reachability matrices
            let matrices = spar_analysis::mode_reachability::compute_reachability_matrices(&inst);

            if matrices.is_empty() {
                eprintln!("No modal components found.");
                return;
            }

            for matrix in &matrices {
                println!(
                    "Component: {} (initial: {})",
                    matrix.component_path.join("/"),
                    matrix.initial_mode
                );
                println!("Modes: {}", matrix.modes.join(", "));
                println!();

                // Print matrix header
                let max_len = matrix.modes.iter().map(|m| m.len()).max().unwrap_or(4);
                print!("{:width$} |", "", width = max_len);
                for m in &matrix.modes {
                    print!(" {:^width$} |", m, width = max_len);
                }
                println!();
                println!(
                    "{}+{}",
                    "-".repeat(max_len + 1),
                    ("-".repeat(max_len + 3) + "+").repeat(matrix.modes.len())
                );

                for (i, src) in matrix.modes.iter().enumerate() {
                    print!("{:width$} |", src, width = max_len);
                    for (j, reachable) in matrix.matrix[i].iter().enumerate() {
                        let mark = if i == j {
                            "."
                        } else if *reachable {
                            "Y"
                        } else {
                            "-"
                        };
                        print!(" {:^width$} |", mark, width = max_len);
                    }
                    println!();
                }
                println!();

                if !matrix.unreachable.is_empty() {
                    println!("Unreachable modes: {}", matrix.unreachable.join(", "));
                }
                if !matrix.dead_transitions.is_empty() {
                    println!("Dead transitions:");
                    for dt in &matrix.dead_transitions {
                        println!(
                            "  {} ({} -> {}): trigger '{}' not connected",
                            dt.name, dt.source, dt.destination, dt.trigger
                        );
                    }
                }
                println!();
            }
        }
    }
}

fn parse_category(s: &str) -> spar_hir_def::item_tree::ComponentCategory {
    use spar_hir_def::item_tree::ComponentCategory;
    match s.to_ascii_lowercase().as_str() {
        "system" => ComponentCategory::System,
        "process" => ComponentCategory::Process,
        "thread" => ComponentCategory::Thread,
        "threadgroup" | "thread-group" | "thread_group" => ComponentCategory::ThreadGroup,
        "processor" => ComponentCategory::Processor,
        "virtualprocessor" | "virtual-processor" | "virtual_processor" => {
            ComponentCategory::VirtualProcessor
        }
        "memory" => ComponentCategory::Memory,
        "bus" => ComponentCategory::Bus,
        "virtualbus" | "virtual-bus" | "virtual_bus" => ComponentCategory::VirtualBus,
        "device" => ComponentCategory::Device,
        "subprogram" => ComponentCategory::Subprogram,
        "subprogramgroup" | "subprogram-group" | "subprogram_group" => {
            ComponentCategory::SubprogramGroup
        }
        "data" => ComponentCategory::Data,
        "abstract" => ComponentCategory::Abstract,
        other => {
            eprintln!("Unknown component category: {other}");
            eprintln!(
                "Valid categories: system, process, thread, threadgroup, processor, \
                 virtualprocessor, memory, bus, virtualbus, device, subprogram, \
                 subprogramgroup, data, abstract"
            );
            process::exit(1);
        }
    }
}

fn cmd_emit(args: &[String]) {
    let mut root: Option<String> = None;
    // Default format is "mermaid" (flowchart).  Also accepts "mermaid-class"
    // and "mermaid-req".
    let mut format: String = "mermaid".to_string();
    let mut categories: Vec<spar_hir_def::item_tree::ComponentCategory> = Vec::new();
    let mut max_depth: Option<usize> = None;
    let mut include_connections = true;
    let mut output: Option<String> = None;
    let mut files: Vec<String> = Vec::new();
    let mut generated_at: Option<String> = None;
    let mut commit: Option<String> = None;
    let mut session: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                if i < args.len() {
                    root = Some(args[i].clone());
                } else {
                    eprintln!("--root requires a value (Package::Type.Impl)");
                    process::exit(1);
                }
            }
            "--generated-at" => {
                i += 1;
                if i < args.len() {
                    generated_at = Some(args[i].clone());
                } else {
                    eprintln!("--generated-at requires a value (e.g. 2026-01-01T00:00:00Z)");
                    process::exit(1);
                }
            }
            "--commit" => {
                i += 1;
                if i < args.len() {
                    commit = Some(args[i].clone());
                } else {
                    eprintln!("--commit requires a value");
                    process::exit(1);
                }
            }
            "--session" => {
                i += 1;
                if i < args.len() {
                    session = Some(args[i].clone());
                } else {
                    eprintln!("--session requires a value (an instance path, e.g. agent.session)");
                    process::exit(1);
                }
            }
            "--format" => {
                i += 1;
                if i < args.len() {
                    let f = args[i].as_str();
                    match f {
                        "mermaid" | "mermaid-class" | "mermaid-req" | "constants" | "linker"
                        | "architecture-v1" | "zwinger-profile" => {
                            format = f.to_string();
                        }
                        other => {
                            eprintln!(
                                "--format only supports 'mermaid' | 'mermaid-class' | 'mermaid-req' | 'constants' | 'linker' | 'architecture-v1' | 'zwinger-profile' (got '{other}')"
                            );
                            process::exit(1);
                        }
                    }
                } else {
                    eprintln!("--format requires a value (mermaid|mermaid-class|mermaid-req)");
                    process::exit(1);
                }
            }
            "--category" => {
                i += 1;
                if i < args.len() {
                    for cat_str in args[i].split(',') {
                        let cat_str = cat_str.trim();
                        if !cat_str.is_empty() {
                            categories.push(parse_category(cat_str));
                        }
                    }
                } else {
                    eprintln!("--category requires a comma-separated list of component categories");
                    process::exit(1);
                }
            }
            "--max-depth" => {
                i += 1;
                if i < args.len() {
                    match args[i].parse::<usize>() {
                        Ok(n) => max_depth = Some(n),
                        Err(_) => {
                            eprintln!("--max-depth requires a non-negative integer");
                            process::exit(1);
                        }
                    }
                } else {
                    eprintln!("--max-depth requires an integer value");
                    process::exit(1);
                }
            }
            "--no-connections" => {
                include_connections = false;
            }
            "-o" | "--output" => {
                i += 1;
                if i < args.len() {
                    output = Some(args[i].clone());
                } else {
                    eprintln!("-o requires an output file path");
                    process::exit(1);
                }
            }
            s if s.starts_with('-') => {
                eprintln!("Unknown option: {s}");
                // #508: an unknown option is a usage error: exit 2, as the
                // top-level dispatcher does (#422).
                process::exit(2);
            }
            s => files.push(s.to_string()),
        }
        i += 1;
    }

    // ── mermaid-req: no AADL files needed ───────────────────────────────────
    if format == "mermaid-req" {
        let req_path = std::path::Path::new("artifacts/requirements.yaml");
        let diagram = spar_mermaid::emit_requirement_diagram(req_path).unwrap_or_else(|e| {
            eprintln!("error: {e}");
            process::exit(1);
        });
        return emit_output(diagram, output);
    }

    // ── zwinger-profile: a zwinger profile's name + network section ────────
    if format == "zwinger-profile" {
        let (Some(root), Some(session)) = (root.as_ref(), session.as_ref()) else {
            eprintln!(
                "zwinger-profile needs --root Package::Type.Impl and --session <instance path>"
            );
            process::exit(1);
        };
        if files.is_empty() {
            eprintln!("Missing file argument(s)");
            process::exit(1);
        }
        let (pkg_name, type_name, impl_name) = parse_root_ref(root);
        let db = spar_hir_def::HirDefDatabase::default();
        let trees = load_sources_or_exit("emit", &files)
            .into_iter()
            .map(|(file_path, source)| {
                let sf = spar_base_db::SourceFile::new(&db, file_path, source);
                spar_hir_def::file_item_tree(&db, sf)
            })
            .collect();
        let scope = spar_hir_def::GlobalScope::from_trees(trees);
        let inst = instantiate_or_exit(
            "emit",
            &scope,
            &spar_hir_def::Name::new(&pkg_name),
            &spar_hir_def::Name::new(&type_name),
            &spar_hir_def::Name::new(&impl_name),
        );
        match zwinger_profile::emit(&inst, session) {
            Ok(content) => return emit_output(content, output),
            Err(e) => {
                eprintln!("error: {e}");
                process::exit(1);
            }
        }
    }

    // ── architecture-v1: warte's Architecture view document (#664) ─────────
    if format == "architecture-v1" {
        let root = root.unwrap_or_else(|| {
            eprintln!("--root Package::Type.Impl is required");
            process::exit(1);
        });
        if files.is_empty() {
            eprintln!("Missing file argument(s)");
            process::exit(1);
        }
        let (pkg_name, type_name, impl_name) = parse_root_ref(&root);
        let db = spar_hir_def::HirDefDatabase::default();
        let mut trees = Vec::new();
        // `source.model` is the first file that declares the root's package.
        let mut declaring: Vec<String> = Vec::new();
        for (file_path, source) in load_sources_or_exit("emit", &files) {
            let sf = spar_base_db::SourceFile::new(&db, file_path.clone(), source);
            let tree = spar_hir_def::file_item_tree(&db, sf);
            if tree
                .packages
                .iter()
                .any(|(_, p)| p.name.as_str().eq_ignore_ascii_case(&pkg_name))
            {
                declaring.push(file_path);
            }
            trees.push(tree);
        }
        let model = declaring.into_iter().next();
        let scope = spar_hir_def::GlobalScope::from_trees(trees);
        let inst = instantiate_or_exit(
            "emit",
            &scope,
            &spar_hir_def::Name::new(&pkg_name),
            &spar_hir_def::Name::new(&type_name),
            &spar_hir_def::Name::new(&impl_name),
        );
        if inst.component_count() == 0 {
            eprintln!(
                "error: root '{}::{}' could not be resolved — check --root spelling and file paths",
                pkg_name, type_name
            );
            process::exit(1);
        }
        let model = model.unwrap_or_else(|| files[0].clone());
        let model = std::path::Path::new(&model)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or(model);
        let generated_at = generated_at.unwrap_or_else(arch_v1::now_utc);
        let src = arch_v1::SourceInfo {
            version: env!("CARGO_PKG_VERSION"),
            model: &model,
            commit: commit.as_deref(),
            generated_at: &generated_at,
        };
        match arch_v1::emit(&inst, &src) {
            Ok(content) => return emit_output(content, output),
            Err(e) => {
                eprintln!("error: {e}");
                process::exit(1);
            }
        }
    }

    // ── constants / linker: hardware-target artifacts from the instance model ─
    if format == "constants" || format == "linker" {
        let root = root.unwrap_or_else(|| {
            eprintln!("--root Package::Type.Impl is required");
            process::exit(1);
        });
        if files.is_empty() {
            eprintln!("Missing file argument(s)");
            process::exit(1);
        }

        let (pkg_name, type_name, impl_name) = parse_root_ref(&root);
        let db = spar_hir_def::HirDefDatabase::default();
        let mut trees = Vec::new();
        for (file_path, source) in load_sources_or_exit("emit", &files) {
            let sf = spar_base_db::SourceFile::new(&db, file_path, source);
            trees.push(spar_hir_def::file_item_tree(&db, sf));
        }
        let scope = spar_hir_def::GlobalScope::from_trees(trees);
        let inst = instantiate_or_exit(
            "emit",
            &scope,
            &spar_hir_def::Name::new(&pkg_name),
            &spar_hir_def::Name::new(&type_name),
            &spar_hir_def::Name::new(&impl_name),
        );

        let result = if format == "constants" {
            spar_codegen::target_gen::emit_constants(&inst, &root)
        } else {
            spar_codegen::target_gen::emit_linker(&inst, &root)
        };
        match result {
            Ok(content) => return emit_output(content, output),
            Err(e) => {
                eprintln!("error: {e}");
                process::exit(1);
            }
        }
    }

    // ── mermaid / mermaid-class: require --root and AADL files ──────────────
    let root = root.unwrap_or_else(|| {
        eprintln!("--root Package::Type.Impl is required");
        process::exit(1);
    });

    if files.is_empty() {
        eprintln!("Missing file argument(s)");
        process::exit(1);
    }

    let (pkg_name, type_name, impl_name) = parse_root_ref(&root);

    let db = spar_hir_def::HirDefDatabase::default();
    let mut trees = Vec::new();

    for (file_path, source) in load_sources_or_exit("emit", &files) {
        let sf = spar_base_db::SourceFile::new(&db, file_path, source);
        trees.push(spar_hir_def::file_item_tree(&db, sf));
    }

    let scope = spar_hir_def::GlobalScope::from_trees(trees);
    let inst = instantiate_or_exit(
        "emit",
        &scope,
        &spar_hir_def::Name::new(&pkg_name),
        &spar_hir_def::Name::new(&type_name),
        &spar_hir_def::Name::new(&impl_name),
    );

    if inst.component_count() == 0 {
        eprintln!(
            "error: root '{}::{}' could not be resolved — check --root spelling and file paths",
            pkg_name, type_name
        );
        process::exit(1);
    }

    let opts = spar_mermaid::MermaidOptions {
        categories,
        max_depth,
        include_connections,
    };

    let diagram = if format == "mermaid-class" {
        spar_mermaid::emit_class_diagram(&inst, &opts)
    } else {
        spar_mermaid::emit_flowchart(&inst, &opts)
    };

    emit_output(diagram, output);
}

/// Write `diagram` to `output` path or stdout.
fn emit_output(diagram: String, output: Option<String>) {
    match output {
        Some(path) => {
            fs::write(&path, &diagram).unwrap_or_else(|e| {
                eprintln!("Cannot write {path}: {e}");
                process::exit(1);
            });
            eprintln!("Wrote {path}");
        }
        None => print!("{diagram}"),
    }
}

fn cmd_render(args: &[String]) {
    let mut root = None;
    let mut output = None;
    let mut format = None;
    let mut files = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                if i < args.len() {
                    root = Some(args[i].clone());
                } else {
                    eprintln!("--root requires a value (Package::Type.Impl)");
                    process::exit(1);
                }
            }
            "--format" => {
                i += 1;
                if i < args.len() {
                    format = Some(args[i].clone());
                } else {
                    eprintln!("--format requires a value (svg|html)");
                    process::exit(1);
                }
            }
            "-o" | "--output" => {
                i += 1;
                if i < args.len() {
                    output = Some(args[i].clone());
                } else {
                    eprintln!("-o requires an output file path");
                    process::exit(1);
                }
            }
            s if s.starts_with('-') => {
                eprintln!("Unknown option: {s}");
                // #508: an unknown option is a usage error: exit 2, as the
                // top-level dispatcher does (#422).
                process::exit(2);
            }
            s => files.push(s.to_string()),
        }
        i += 1;
    }

    let root = root.unwrap_or_else(|| {
        eprintln!("--root Package::Type.Impl is required");
        process::exit(1);
    });

    if files.is_empty() {
        eprintln!("Missing file argument(s)");
        process::exit(1);
    }

    let (pkg_name, type_name, impl_name) = parse_root_ref(&root);

    let db = spar_hir_def::HirDefDatabase::default();
    let mut trees = Vec::new();

    for (file_path, source) in load_sources_or_exit("render", &files) {
        let sf = spar_base_db::SourceFile::new(&db, file_path, source);
        trees.push(spar_hir_def::file_item_tree(&db, sf));
    }

    let scope = spar_hir_def::GlobalScope::from_trees(trees);
    let inst = instantiate_or_exit(
        "render",
        &scope,
        &spar_hir_def::Name::new(&pkg_name),
        &spar_hir_def::Name::new(&type_name),
        &spar_hir_def::Name::new(&impl_name),
    );

    eprintln!(
        "Rendering {}::{}. ({} components)",
        pkg_name,
        type_name,
        inst.component_count()
    );

    let render_opts = spar_render::RenderOptions {
        interactive: true,
        ..Default::default()
    };

    let content = match format.as_deref() {
        Some("html") => {
            let html_opts = etch::html::HtmlOptions {
                title: format!("{pkg_name}::{type_name}"),
                ..Default::default()
            };
            spar_render::render_instance_html(&inst, &render_opts, &html_opts)
        }
        _ => spar_render::render_instance(&inst, &render_opts),
    };

    match output {
        Some(path) => {
            fs::write(&path, &content).unwrap_or_else(|e| {
                eprintln!("Cannot write {path}: {e}");
                process::exit(1);
            });
            eprintln!("Wrote {}", path);
        }
        None => print!("{content}"),
    }
}

fn cmd_verify(args: &[String]) {
    let mut root = None;
    let mut format = None;
    let mut positional = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                if i < args.len() {
                    root = Some(args[i].clone());
                } else {
                    eprintln!("--root requires a value (Package::Type.Impl)");
                    process::exit(1);
                }
            }
            "--format" => {
                i += 1;
                if i < args.len() {
                    format = Some(args[i].clone());
                } else {
                    eprintln!("--format requires a value (text|json)");
                    process::exit(1);
                }
            }
            s if s.starts_with('-') => {
                eprintln!("Unknown option: {s}");
                // #508: an unknown option is a usage error: exit 2, as the
                // top-level dispatcher does (#422).
                process::exit(2);
            }
            s => positional.push(s.to_string()),
        }
        i += 1;
    }

    let root = root.unwrap_or_else(|| {
        eprintln!("--root Package::Type.Impl is required");
        process::exit(1);
    });

    if positional.is_empty() {
        eprintln!("Missing requirements.toml argument");
        process::exit(1);
    }

    let req_path = &positional[0];
    let files = &positional[1..];

    if files.is_empty() {
        eprintln!("Missing AADL file argument(s)");
        process::exit(1);
    }

    // Parse requirements
    let req_file = verify::parse_requirements(req_path);

    if req_file.requirement.is_empty() && req_file.assertion.is_empty() {
        eprintln!("No requirements or assertions found in {req_path}");
        process::exit(0);
    }

    // A name no analysis has matches no diagnostic, so it is an error.
    verify::refuse_unknown_analyses(&req_file);

    // Parse root reference
    let (pkg_name, type_name, impl_name) = parse_root_ref(&root);

    // The builder below fabricates an empty root for a name it cannot resolve,
    // and every requirement passes on that, so look the name up first (#417).
    // Only the name: the instance limit is the builder's to report. Exit 1: 2
    // is a usage error only.
    let sources = load_sources_or_exit("verify", files);
    let hir_db = spar_hir::Database::from_aadl(&sources);
    let root_impl = hir_db.find_classifier(&root);
    if !matches!(root_impl, Some(spar_hir::Classifier::Implementation(_))) {
        report_unresolvable_root(&root, &hir_db);
        process::exit(1);
    }

    // Parse all AADL files and build item trees
    let db = spar_hir_def::HirDefDatabase::default();
    let mut trees = Vec::new();

    for (file_path, source) in sources {
        let sf = spar_base_db::SourceFile::new(&db, file_path, source);
        trees.push(spar_hir_def::file_item_tree(&db, sf));
    }

    // Build global scope and run ItemTree-level checks
    let scope = spar_hir_def::GlobalScope::from_trees(trees.clone());
    let mut diagnostics = Vec::new();

    for tree in &trees {
        diagnostics.extend(spar_analysis::naming_rules::check_naming_rules(tree));
        diagnostics.extend(spar_analysis::category_check::check_category_rules(tree));
        diagnostics.extend(spar_analysis::extends_rules::check_extends_rules(tree));
        diagnostics.extend(spar_analysis::property_rules::check_duplicate_associations(
            tree,
        ));
        diagnostics.extend(spar_analysis::property_set_refs::check_property_set_refs(
            tree, &scope,
        ));
    }

    // Instantiate root system
    let inst = instantiate_or_exit(
        "verify",
        &scope,
        &spar_hir_def::Name::new(&pkg_name),
        &spar_hir_def::Name::new(&type_name),
        &spar_hir_def::Name::new(&impl_name),
    );

    eprintln!(
        "Instantiated {}::{}.{} ({} components)",
        pkg_name,
        type_name,
        impl_name,
        inst.component_count()
    );
    eprintln!();

    // Run all analyses
    diagnostics.extend(run_all_analyses(&inst));

    // Evaluate requirements against diagnostics
    let mut report = verify::evaluate(&req_file.requirement, &diagnostics, &root);

    // Evaluate assertions against the instance model + diagnostics
    if !req_file.assertion.is_empty() {
        let ctx = assertion::EvalContext {
            instance: &inst,
            diagnostics: &diagnostics,
        };
        let assertion_results = assertion::evaluate_assertions(&req_file.assertion, &ctx);

        // Count assertion pass/fail and merge into report totals
        let assertion_passed = assertion_results
            .iter()
            .filter(|r| r.status == verify::Status::Pass)
            .count();
        let assertion_failed = assertion_results
            .iter()
            .filter(|r| r.status != verify::Status::Pass)
            .count();

        report.total += assertion_results.len();
        report.passed += assertion_passed;
        report.failed += assertion_failed;
        report.assertions = assertion_results;
    }

    // Output
    if format.as_deref() == Some("json") {
        println!("{}", serde_json::to_string_pretty(&report).unwrap());
    } else {
        verify::print_text_report(&report);
    }

    if report.failed > 0 {
        process::exit(1);
    }
}

// ── Analysis helpers ────────────────────────────────────────────────

/// Create an AnalysisRunner with all built-in analyses and run them.
fn run_all_analyses(
    inst: &spar_hir_def::instance::SystemInstance,
) -> Vec<spar_analysis::AnalysisDiagnostic> {
    let mut runner = spar_analysis::AnalysisRunner::new();
    runner.register_all();
    runner.run_all(inst)
}

/// Variant of [`run_all_analyses`] that swaps in the PMOO/LUDB-enabled
/// [`spar_analysis::wctt::WcttAnalysis`] when `pmoo` is `true`. Default
/// (`pmoo = false`) is byte-identical to [`run_all_analyses`].
fn run_all_analyses_with_pmoo(
    inst: &spar_hir_def::instance::SystemInstance,
    pmoo: bool,
) -> Vec<spar_analysis::AnalysisDiagnostic> {
    if !pmoo {
        return run_all_analyses(inst);
    }
    // Register every analysis except `WcttAnalysis`, then add the
    // PMOO/LUDB-configured variant in its place. Keeps the runner's
    // diagnostic order stable while flipping just the WCTT pass.
    let mut runner = spar_analysis::AnalysisRunner::new();
    runner.register_all_except_wctt();
    runner.register(Box::new(spar_analysis::wctt::WcttAnalysis::with_pmoo()));
    runner.run_all(inst)
}

/// Per-SOM variant of [`run_all_analyses_with_pmoo`].
fn run_all_analyses_per_som_with_pmoo(
    inst: &spar_hir_def::instance::SystemInstance,
    pmoo: bool,
) -> Vec<spar_analysis::AnalysisDiagnostic> {
    if !pmoo {
        return run_all_analyses_per_som(inst);
    }
    let mut runner = spar_analysis::AnalysisRunner::new();
    runner.register_all_except_wctt();
    runner.register(Box::new(spar_analysis::wctt::WcttAnalysis::with_pmoo()));
    runner.run_all_per_som(inst)
}

/// Demote diagnostics matching any user-supplied `--allow` category
/// from Error to Warning. Today the only recognised category is
/// `arinc-partition-isolation` (matched by message-substring); the
/// helper is structured so adding new categories is just adding a
/// new arm here.
fn apply_allow_categories(
    diagnostics: &mut [spar_analysis::AnalysisDiagnostic],
    allow_categories: &[String],
) {
    use spar_analysis::Severity;
    for cat in allow_categories {
        match cat.as_str() {
            "arinc-partition-isolation" => {
                for d in diagnostics.iter_mut() {
                    if d.analysis == "arinc653"
                        && d.message.contains("ARINC-PARTITION-ISOLATION")
                        && d.severity == Severity::Error
                    {
                        d.severity = Severity::Warning;
                    }
                }
            }
            other => {
                eprintln!("warning: unknown --allow category: '{}'", other);
            }
        }
    }
}

/// Create an AnalysisRunner and run mode-independent analyses once plus
/// mode-dependent analyses per System Operation Mode.
fn run_all_analyses_per_som(
    inst: &spar_hir_def::instance::SystemInstance,
) -> Vec<spar_analysis::AnalysisDiagnostic> {
    let mut runner = spar_analysis::AnalysisRunner::new();
    runner.register_all();
    runner.run_all_per_som(inst)
}

/// Print diagnostics grouped by severity with colored output.
/// Returns `true` if any errors were found.
fn print_diagnostics(diagnostics: &[spar_analysis::AnalysisDiagnostic]) -> bool {
    use spar_analysis::Severity;

    // Group by severity: errors first, then warnings, then info
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let mut infos = Vec::new();

    for diag in diagnostics {
        match diag.severity {
            Severity::Error => errors.push(diag),
            Severity::Warning => warnings.push(diag),
            Severity::Info => infos.push(diag),
        }
    }

    // Print errors
    for diag in &errors {
        let path_str = diag.path.join("/");
        eprintln!(
            "\x1b[1;31m[ERROR]\x1b[0m   {}: {} \x1b[2m(at {})\x1b[0m",
            diag.analysis, diag.message, path_str
        );
    }

    // Print warnings
    for diag in &warnings {
        let path_str = diag.path.join("/");
        eprintln!(
            "\x1b[1;33m[WARNING]\x1b[0m {}: {} \x1b[2m(at {})\x1b[0m",
            diag.analysis, diag.message, path_str
        );
    }

    // Print infos
    for diag in &infos {
        let path_str = diag.path.join("/");
        eprintln!(
            "\x1b[1;34m[INFO]\x1b[0m    {}: {} \x1b[2m(at {})\x1b[0m",
            diag.analysis, diag.message, path_str
        );
    }

    // Summary
    eprintln!();
    eprintln!(
        "Analysis complete: {} error(s), {} warning(s), {} info(s)",
        errors.len(),
        warnings.len(),
        infos.len()
    );

    !errors.is_empty()
}

// ── Instance tree printing ──────────────────────────────────────────

fn print_instance_tree(
    inst: &spar_hir_def::instance::SystemInstance,
    idx: spar_hir_def::instance::ComponentInstanceIdx,
    indent: usize,
) {
    let comp = inst.component(idx);
    let pad = " ".repeat(indent);
    let impl_suffix = comp
        .impl_name
        .as_ref()
        .map(|i| format!(".{}", i))
        .unwrap_or_default();
    println!(
        "{}{} : {} {}::{}{}",
        pad, comp.name, comp.category, comp.package, comp.type_name, impl_suffix
    );

    for &fi in &comp.features {
        let f = &inst.features[fi];
        let dir = f.direction.map(|d| format!("{:?} ", d)).unwrap_or_default();
        println!("{}  feature {} : {}{:?}", pad, f.name, dir, f.kind);
    }

    for &ci in &comp.connections {
        let c = &inst.connections[ci];
        let arrow = if c.is_bidirectional { "<->" } else { "->" };
        let end = |e: &Option<spar_hir_def::instance::ConnectionEnd>| {
            e.as_ref().map_or_else(
                || "?".to_string(),
                |e| end_text(e.subcomponent.as_ref(), &e.feature),
            )
        };
        println!(
            "{}  connection {} : {:?} {} {} {}",
            pad,
            c.name,
            c.kind,
            end(&c.src),
            arrow,
            end(&c.dst)
        );
    }

    for &child in &comp.children {
        print_instance_tree(inst, child, indent + 2);
    }
}

fn cmd_codegen(args: &[String]) {
    let mut root = None;
    let mut output = None;
    let mut format = None;
    let mut verify = None;
    let mut rivet = false;
    let mut dry_run = false;
    let mut files = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                if i < args.len() {
                    root = Some(args[i].clone());
                } else {
                    eprintln!("--root requires a value (Package::Type.Impl)");
                    process::exit(1);
                }
            }
            "--output" | "-o" => {
                i += 1;
                if i < args.len() {
                    output = Some(args[i].clone());
                } else {
                    eprintln!("--output requires a directory path");
                    process::exit(1);
                }
            }
            "--format" => {
                i += 1;
                if i < args.len() {
                    format = Some(args[i].clone());
                } else {
                    eprintln!("--format requires a value (rust|wit|both)");
                    process::exit(1);
                }
            }
            "--verify" => {
                i += 1;
                if i < args.len() {
                    verify = Some(args[i].clone());
                } else {
                    eprintln!("--verify requires a value (all|build|test|proof)");
                    process::exit(1);
                }
            }
            "--rivet" => rivet = true,
            "--dry-run" => dry_run = true,
            s if s.starts_with('-') => {
                eprintln!("Unknown option: {s}");
                // #508: an unknown option is a usage error: exit 2, as the
                // top-level dispatcher does (#422).
                process::exit(2);
            }
            s => files.push(s.to_string()),
        }
        i += 1;
    }

    let root = root.unwrap_or_else(|| {
        eprintln!("--root Package::Type.Impl is required");
        process::exit(1);
    });

    if files.is_empty() {
        eprintln!("Missing file argument(s)");
        process::exit(1);
    }

    let output_format = match format.as_deref() {
        Some("rust") => spar_codegen::OutputFormat::Rust,
        Some("wit") => spar_codegen::OutputFormat::Wit,
        Some("both") => spar_codegen::OutputFormat::Both,
        None => spar_codegen::OutputFormat::Both,
        Some(other) => {
            eprintln!("Unknown format: {other} (expected rust|wit|both)");
            process::exit(1);
        }
    };

    let verify_mode = match verify.as_deref() {
        Some("all") => Some(spar_codegen::VerifyMode::All),
        Some("build") => Some(spar_codegen::VerifyMode::Build),
        Some("test") => Some(spar_codegen::VerifyMode::Test),
        Some("proof") => Some(spar_codegen::VerifyMode::Proof),
        None => None,
        Some(other) => {
            eprintln!("Unknown verify mode: {other} (expected all|build|test|proof)");
            process::exit(1);
        }
    };

    let (pkg_name, type_name, impl_name) = parse_root_ref(&root);

    // Parse all files and build item trees
    let db = spar_hir_def::HirDefDatabase::default();
    let mut trees = Vec::new();

    for (file_path, source) in load_sources_or_exit("codegen", &files) {
        let sf = spar_base_db::SourceFile::new(&db, file_path, source);
        trees.push(spar_hir_def::file_item_tree(&db, sf));
    }

    let scope = spar_hir_def::GlobalScope::from_trees(trees.clone());

    // #445: a property whose set or name no loaded file declares is read by
    // nothing. analyze, verify and diff report it; codegen did not, so a user
    // who only ran codegen could not tell an invented property from a
    // satisfied one. Reported here with the same severities; a Warning does
    // not change codegen's exit status.
    let property_diags: Vec<_> = trees
        .iter()
        .flat_map(|tree| spar_analysis::property_set_refs::check_property_set_refs(tree, &scope))
        .collect();
    for diag in &property_diags {
        let label = match diag.severity {
            spar_analysis::Severity::Error => "\x1b[1;31m[ERROR]\x1b[0m  ",
            spar_analysis::Severity::Warning => "\x1b[1;33m[WARNING]\x1b[0m",
            spar_analysis::Severity::Info => "\x1b[1;34m[INFO]\x1b[0m   ",
        };
        eprintln!(
            "{label} {}: {} \x1b[2m(at {})\x1b[0m",
            diag.analysis,
            diag.message,
            diag.path.join("/")
        );
    }

    let inst = instantiate_or_exit(
        "generate code",
        &scope,
        &spar_hir_def::Name::new(&pkg_name),
        &spar_hir_def::Name::new(&type_name),
        &spar_hir_def::Name::new(&impl_name),
    );

    eprintln!(
        "Generating code for {}::{}. ({} components)",
        pkg_name,
        type_name,
        inst.component_count()
    );

    let output_dir = output.unwrap_or_else(|| "generated".to_string());

    let config = spar_codegen::CodegenConfig {
        root_name: format!("{pkg_name}_{type_name}"),
        output_dir: output_dir.clone(),
        format: output_format,
        verify: verify_mode,
        rivet,
        dry_run,
    };

    let result = spar_codegen::generate(&inst, &scope, &config).unwrap_or_else(|e| {
        eprint!("{e}");
        process::exit(1);
    });

    if dry_run {
        eprintln!(
            "Dry run: {}",
            summarise_codegen_output(&result.files, output_format)
        );
        for file in &result.files {
            println!("{}/{}", output_dir, file.path);
        }
        maybe_print_empty_wit_hint(&result.files, output_format);
    } else {
        for file in &result.files {
            // Validate that the generated file path does not escape the
            // output directory via path traversal (e.g., "../" components).
            if !is_safe_generated_path(&file.path) {
                eprintln!("Refusing to write file with unsafe path: {}", file.path);
                process::exit(1);
            }
            let full_path = format!("{}/{}", output_dir, file.path);
            // Create parent directories
            if let Some(parent) = std::path::Path::new(&full_path).parent() {
                fs::create_dir_all(parent).unwrap_or_else(|e| {
                    eprintln!("Cannot create directory {}: {e}", parent.display());
                    process::exit(1);
                });
            }
            fs::write(&full_path, &file.content).unwrap_or_else(|e| {
                eprintln!("Cannot write {full_path}: {e}");
                process::exit(1);
            });
        }
        eprintln!(
            "codegen: {} to {output_dir}/",
            summarise_codegen_output(&result.files, output_format)
        );
        maybe_print_empty_wit_hint(&result.files, output_format);
    }
}

/// Categorise a generated file by extension / well-known name.
///
/// `(extension_tag, count_label)` — the tag is used for the empty-WIT
/// hint, the label is what shows up in the summary line.
///
/// Counts each output PATH once (#543): two entries for one path are one file
/// on disk, the second having overwritten the first, so they must not count
/// twice. (`spar_codegen::generate` already refuses a duplicate path; this
/// keeps the summary honest for any caller that does not.)
fn codegen_file_categories(files: &[spar_codegen::GeneratedFile]) -> [(u32, &'static str); 5] {
    let mut wit = 0u32;
    let mut rust = 0u32;
    let mut workspace = 0u32;
    let mut config = 0u32;
    let mut other = 0u32;
    for file in unique_paths(files) {
        let path = std::path::Path::new(file);
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        match (ext, name) {
            ("wit", _) => wit += 1,
            ("rs", _) => rust += 1,
            (_, "Cargo.toml" | "Cargo.lock" | "BUILD.bazel" | "WORKSPACE") => workspace += 1,
            ("toml", _) => config += 1,
            _ => other += 1,
        }
    }
    [
        (wit, ".wit"),
        (rust, ".rs"),
        (workspace, "workspace"),
        (config, "config"),
        (other, "other"),
    ]
}

/// The distinct output paths of `files`: what actually lands on disk.
fn unique_paths(files: &[spar_codegen::GeneratedFile]) -> std::collections::BTreeSet<&str> {
    files.iter().map(|f| f.path.as_str()).collect()
}

/// One-line summary like
/// `wrote 7 files (1 .wit, 4 .rs, 2 workspace) (format: both)`.
///
/// The format label answers "did spar honour my `--format`?" at a
/// glance, and the per-category counts answer "what got produced?" —
/// the silent default-`both` failure mode (Rust + workspace files but
/// zero `.wit` when the model has no `process` subcomponents) is
/// immediately visible from this line alone.
fn summarise_codegen_output(
    files: &[spar_codegen::GeneratedFile],
    format: spar_codegen::OutputFormat,
) -> String {
    let cats = codegen_file_categories(files);
    let format_label = match format {
        spar_codegen::OutputFormat::Rust => "rust",
        spar_codegen::OutputFormat::Wit => "wit",
        spar_codegen::OutputFormat::Both => "both",
    };
    let mut parts: Vec<String> = Vec::new();
    for (n, label) in cats {
        if n > 0 {
            parts.push(format!("{n} {label}"));
        }
    }
    let body = if parts.is_empty() {
        "empty".to_string()
    } else {
        parts.join(", ")
    };
    let total = unique_paths(files).len();
    let noun = if total == 1 { "file" } else { "files" };
    format!("wrote {total} {noun} ({body}) (format: {format_label})")
}

/// Explain the silent failure mode: when WIT was requested (`--format wit`
/// or the default `--format both`) but zero `.wit` files were emitted,
/// the AADL model has no `process` subcomponents to generate interfaces
/// for. This is the most common confusing case — agents see "the other
/// files but no wit" and don't know why — so the hint is worth a few
/// lines of stdout.
fn maybe_print_empty_wit_hint(
    files: &[spar_codegen::GeneratedFile],
    format: spar_codegen::OutputFormat,
) {
    let asked_for_wit = matches!(
        format,
        spar_codegen::OutputFormat::Wit | spar_codegen::OutputFormat::Both
    );
    if !asked_for_wit {
        return;
    }
    let wit_count = codegen_file_categories(files)[0].0;
    if wit_count > 0 {
        return;
    }
    eprintln!(
        "hint: --format {} emits one .wit interface per AADL `process` subcomponent;",
        match format {
            spar_codegen::OutputFormat::Wit => "wit",
            _ => "both",
        }
    );
    eprintln!("      this model has 0 processes — add `process` declarations to the system");
    eprintln!("      implementation, or pass --format rust for thread skeletons only.");
}

/// Check that a generated file path is safe to write under the output directory.
///
/// Rejects paths that could escape the output directory:
/// - Paths containing `..` components (directory traversal)
/// - Absolute paths starting with `/` or `\`
fn is_safe_generated_path(path: &str) -> bool {
    !std::path::Path::new(path)
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
        && !path.starts_with('/')
        && !path.starts_with('\\')
}

pub(crate) fn parse_root_ref(s: &str) -> (String, String, String) {
    // Expected format: Package::Type.Impl
    // The package itself may have `::` in its name.
    let parts: Vec<&str> = s.rsplitn(2, "::").collect();
    if parts.len() != 2 {
        eprintln!("Invalid root reference: expected Package::Type.Impl, got: {s}");
        process::exit(1);
    }
    let pkg = parts[1].to_string();
    let type_impl: Vec<&str> = parts[0].splitn(2, '.').collect();
    if type_impl.len() != 2 {
        eprintln!("Invalid root reference: expected Package::Type.Impl, got: {s}");
        process::exit(1);
    }
    (pkg, type_impl[0].to_string(), type_impl[1].to_string())
}

/// Read every model file and refuse the model if any of them does not parse.
///
/// THE parse gate for every subcommand that loads an AADL model (#552). A
/// parse error is fatal: the command prints exactly the lines `spar parse`
/// prints for the first file that fails, then `Cannot <verb>: parse errors in
/// <file>`, and exits 1 (as `parse` does) before it builds an instance or
/// writes any output. Before this, each command carried its own load loop and
/// only some checked `parsed.ok()`: `instance`, `modes`, `emit`, `render` and
/// `diff` lowered the error-recovered tree and exited 0 on a model `parse`
/// rejected, with the offending declaration silently gone.
///
/// A new command that loads a model goes through here; the CLI test
/// `load_refuses_parse_errors.rs` iterates `spar --help` so one that does not
/// is caught.
fn load_sources_or_exit(verb: &str, files: &[String]) -> Vec<(String, String)> {
    let sources: Vec<(String, String)> = files.iter().map(|f| (f.clone(), read_file(f))).collect();
    refuse_parse_errors(verb, &sources);
    sources
}

/// Exit 1 with `spar parse`'s diagnostic if any of `sources` does not parse.
/// See [`load_sources_or_exit`]; this is the half for sources that were not
/// read from the file system (`diff` resolves them from refs or directories).
fn refuse_parse_errors(verb: &str, sources: &[(String, String)]) {
    if let Some((path, report)) = spar_cli::load::first_parse_failure(sources) {
        eprint!("{report}");
        eprintln!("Cannot {verb}: parse errors in {path}");
        process::exit(1);
    }
}

fn read_file(path: &str) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| {
        eprintln!("Cannot read {path}: {e}");
        process::exit(1);
    })
}
fn cmd_sysml2_parse(args: &[String]) {
    let mut files = Vec::new();
    for arg in args {
        match arg.as_str() {
            s if s.starts_with('-') => {
                eprintln!("Unknown option: {s}");
                print_sysml2_usage();
                // #508: an unknown option is a usage error: exit 2, as the
                // top-level dispatcher does (#422).
                process::exit(2);
            }
            s => files.push(s.to_string()),
        }
    }

    if files.is_empty() {
        eprintln!("Missing file argument");
        process::exit(1);
    }

    let mut has_errors = false;
    for file_path in &files {
        let source = read_file(file_path);
        let parsed = spar_sysml2::parse(&source);

        println!("=== {} ===", file_path);
        println!("{:#?}", parsed.syntax_node());

        if parsed.ok() {
            eprintln!("{}: OK", file_path);
        } else {
            has_errors = true;
            for err in parsed.errors() {
                let (line, col) = spar_base_db::offset_to_line_col(&source, err.offset);
                eprintln!("{}:{}:{}: {}", file_path, line, col, err.msg);
            }
        }
    }

    if has_errors {
        process::exit(1);
    }
}

fn cmd_sysml2_lower(args: &[String]) {
    let mut output_path: Option<String> = None;
    let mut files = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--output" => {
                i += 1;
                if i < args.len() {
                    output_path = Some(args[i].clone());
                } else {
                    eprintln!("-o requires a value");
                    process::exit(1);
                }
            }
            s if s.starts_with('-') => {
                eprintln!("Unknown option: {s}");
                print_sysml2_usage();
                // #508: an unknown option is a usage error: exit 2, as the
                // top-level dispatcher does (#422).
                process::exit(2);
            }
            s => files.push(s.to_string()),
        }
        i += 1;
    }

    if files.is_empty() {
        eprintln!("Missing file argument");
        process::exit(1);
    }

    // Parse and lower all files (concatenate source)
    let mut all_source = String::new();
    for file_path in &files {
        let source = read_file(file_path);
        if !all_source.is_empty() {
            all_source.push('\n');
        }
        all_source.push_str(&source);
    }

    let parsed = spar_sysml2::parse(&all_source);
    if !parsed.ok() {
        for err in parsed.errors() {
            let (line, col) = spar_base_db::offset_to_line_col(&all_source, err.offset);
            eprintln!("parse error at {}:{}: {}", line, col, err.msg);
        }
        process::exit(1);
    }

    // REQ-SYSML2-PROPERTY-VALUES-001: the lowering's diagnostics (constructs
    // it cannot translate, units of the wrong dimension) used to be computed
    // and discarded here, so a dropped value was invisible. They are
    // warnings: the AADL that could be lowered is still written, exit 0.
    let (tree, diagnostics) = spar_sysml2::lower::lower_to_aadl_with_diagnostics(&parsed);
    for d in &diagnostics {
        let (line, col) = spar_base_db::offset_to_line_col(&all_source, d.offset);
        eprintln!("warning at {}:{}: {}", line, col, d.msg);
    }
    let aadl = spar_sysml2::lower::item_tree_to_aadl(&tree);

    match output_path {
        Some(path) => {
            fs::write(&path, &aadl).unwrap_or_else(|e| {
                eprintln!("Cannot write {path}: {e}");
                process::exit(1);
            });
            eprintln!("Wrote AADL output to {path}");
        }
        None => {
            print!("{aadl}");
        }
    }
}

/// `spar dbc <file.dbc> [-o out.aadl] [--package Name]`
///
/// Ingest a Vector CAN database (`.dbc`) and emit AADL v2.3 source text
/// describing the CAN network (bus + one device per node + message frames as
/// data types). The emitted text is ordinary AADL — feed it to `spar instance`
/// / `spar analyze` like any other model.
fn cmd_dbc(args: &[String]) {
    let mut output_path: Option<String> = None;
    let mut package = String::from("Can_Network");
    let mut input: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--output" => {
                i += 1;
                if i < args.len() {
                    output_path = Some(args[i].clone());
                } else {
                    eprintln!("-o requires a value");
                    process::exit(1);
                }
            }
            "--package" | "-p" => {
                i += 1;
                if i < args.len() {
                    package = args[i].clone();
                } else {
                    eprintln!("--package requires a value");
                    process::exit(1);
                }
            }
            "--help" | "-h" => {
                eprintln!("Usage: spar dbc <file.dbc> [-o output.aadl] [--package Name]");
                process::exit(0);
            }
            s if s.starts_with('-') => {
                eprintln!("Unknown option: {s}");
                // #508: an unknown option is a usage error: exit 2, as the
                // top-level dispatcher does (#422).
                process::exit(2);
            }
            s => {
                if input.is_some() {
                    eprintln!("Only one .dbc file may be given");
                    process::exit(1);
                }
                input = Some(s.to_string());
            }
        }
        i += 1;
    }

    let Some(input) = input else {
        eprintln!("Usage: spar dbc <file.dbc> [-o output.aadl] [--package Name]");
        process::exit(1);
    };

    let source = read_file(&input);
    let (aadl, warnings) =
        spar_dbc::dbc_to_aadl_with_report(&source, &package).unwrap_or_else(|e| {
            eprintln!("{e}");
            process::exit(1);
        });
    // REQ-DBC-CYCLE-TIME-001: a frame that reaches the model without a rate is
    // said so here, not left for an analysis to find as a silent gap.
    for w in &warnings {
        eprintln!("warning: dbc: {w}");
    }

    match output_path {
        Some(path) => {
            fs::write(&path, &aadl).unwrap_or_else(|e| {
                eprintln!("Cannot write {path}: {e}");
                process::exit(1);
            });
            eprintln!("Wrote AADL output to {path}");
        }
        None => print!("{aadl}"),
    }
}

fn cmd_sysml2_extract(args: &[String]) {
    let mut output_path: Option<String> = None;
    let mut files = Vec::new();
    let mut include_architecture = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--requirements" => { /* default, kept for backwards compat */ }
            "--include-architecture" | "--arch" => {
                include_architecture = true;
            }
            "-o" | "--output" => {
                i += 1;
                if i < args.len() {
                    output_path = Some(args[i].clone());
                } else {
                    eprintln!("-o requires a value");
                    process::exit(1);
                }
            }
            s if s.starts_with('-') => {
                eprintln!("Unknown option: {s}");
                // #508: an unknown option is a usage error: exit 2, as the
                // top-level dispatcher does (#422).
                process::exit(2);
            }
            s => files.push(s.to_string()),
        }
        i += 1;
    }

    if files.is_empty() {
        eprintln!("Missing file argument");
        process::exit(1);
    }

    // Parse all files
    let mut all_source = String::new();
    for file_path in &files {
        let source = read_file(file_path);
        if !all_source.is_empty() {
            all_source.push('\n');
        }
        all_source.push_str(&source);
    }

    let parsed = spar_sysml2::parse(&all_source);
    if !parsed.ok() {
        for err in parsed.errors() {
            let (line, col) = spar_base_db::offset_to_line_col(&all_source, err.offset);
            eprintln!("parse error at {}:{}: {}", line, col, err.msg);
        }
        process::exit(1);
    }

    let yaml = if include_architecture {
        spar_sysml2::extract::extract_all_yaml(&parsed, true)
    } else {
        spar_sysml2::extract::extract_requirements(&parsed)
    };

    match output_path {
        Some(path) => {
            fs::write(&path, &yaml).unwrap_or_else(|e| {
                eprintln!("Cannot write {path}: {e}");
                process::exit(1);
            });
            let kind = if include_architecture {
                "requirements + architecture"
            } else {
                "requirements"
            };
            eprintln!("Wrote {kind} YAML to {path}");
        }
        None => {
            print!("{yaml}");
        }
    }
}

fn cmd_sysml2_generate(args: &[String]) {
    let mut output_path: Option<String> = None;
    let mut files = Vec::new();
    let mut from_rivet = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--from-rivet" => {
                from_rivet = true;
            }
            "-o" | "--output" => {
                i += 1;
                if i < args.len() {
                    output_path = Some(args[i].clone());
                } else {
                    eprintln!("-o requires a value");
                    process::exit(1);
                }
            }
            s if s.starts_with('-') => {
                eprintln!("Unknown option: {s}");
                // #508: an unknown option is a usage error: exit 2, as the
                // top-level dispatcher does (#422).
                process::exit(2);
            }
            s => files.push(s.to_string()),
        }
        i += 1;
    }

    if !from_rivet {
        eprintln!("Usage: spar sysml2 generate --from-rivet <rivet-yaml-file> [-o output.sysml]");
        process::exit(1);
    }

    if files.is_empty() {
        eprintln!("Missing rivet YAML file argument");
        process::exit(1);
    }

    // Read and parse rivet YAML
    let mut all_yaml = String::new();
    for file_path in &files {
        let source = read_file(file_path);
        all_yaml.push_str(&source);
        all_yaml.push('\n');
    }

    let artifacts = spar_sysml2::generate::parse_rivet_yaml(&all_yaml);
    if artifacts.is_empty() {
        eprintln!("No artifacts found in rivet YAML");
        process::exit(1);
    }

    let sysml = spar_sysml2::generate::generate_sysml2(&artifacts);

    match output_path {
        Some(path) => {
            fs::write(&path, &sysml).unwrap_or_else(|e| {
                eprintln!("Cannot write {path}: {e}");
                process::exit(1);
            });
            eprintln!(
                "Generated SysML v2 from {} artifacts → {path}",
                artifacts.len()
            );
        }
        None => {
            print!("{sysml}");
        }
    }
}

fn print_sysml2_usage() {
    eprintln!("Usage: spar sysml2 <subcommand> [options] <file>");
    eprintln!();
    eprintln!("Subcommands:");
    eprintln!("  parse    Parse a SysML v2 file and show the syntax tree");
    eprintln!("  lower    [-o out.aadl] Lower SysML v2 to AADL");
    eprintln!("  extract  Extract requirements to rivet YAML");
    eprintln!("  generate Generate SysML v2 from rivet YAML (--from-rivet)");
}

fn cmd_sysml2(args: &[String]) {
    if args.is_empty() {
        print_sysml2_usage();
        process::exit(1);
    }

    match args[0].as_str() {
        "parse" => cmd_sysml2_parse(&args[1..]),
        "lower" => cmd_sysml2_lower(&args[1..]),
        "extract" => cmd_sysml2_extract(&args[1..]),
        "generate" => cmd_sysml2_generate(&args[1..]),
        // #508: an unknown option or subcommand is a usage error (2).
        s if s.starts_with('-') => {
            eprintln!("Unknown option: {s}");
            print_sysml2_usage();
            process::exit(2);
        }
        other => {
            eprintln!("Unknown sysml2 subcommand: {other}");
            print_sysml2_usage();
            process::exit(2);
        }
    }
}

#[cfg(test)]
mod codegen_summary_tests {
    use super::*;

    fn file(path: &str) -> spar_codegen::GeneratedFile {
        spar_codegen::GeneratedFile {
            path: path.to_string(),
            content: String::new(),
        }
    }

    // rivet: verifies REQ-CODEGEN-OUTPUT-PATHS-UNIQUE-001
    #[test]
    fn summary_counts_each_output_path_once() {
        // #543: two entries for one path are ONE file on disk (the second
        // overwrote the first), so the summary must say 2 files, not 3.
        let files = [
            file("wit/app.wit"),
            file("config/app.toml"),
            file("wit/app.wit"),
        ];
        assert_eq!(
            summarise_codegen_output(&files, spar_codegen::OutputFormat::Both),
            "wrote 2 files (1 .wit, 1 config) (format: both)"
        );
    }
}
