//! Code generation from AADL instance models.
//!
//! This crate generates implementation artifacts from a fully instantiated
//! AADL system model:
//!
//! - **wit_gen**: WIT interface definitions per process
//! - **rust_gen**: Rust component skeletons per thread
//! - **config_gen**: TOML/JSON configuration files
//! - **test_gen**: Test harnesses per thread
//! - **target_gen**: hardware-target constants module + linker memory map
//! - **proof_gen**: Lean4 scheduling proofs + Kani harnesses
//! - **doc_gen**: Rivet design documents with YAML frontmatter
//! - **workspace_gen**: Cargo.toml + BUILD.bazel workspace generation

pub mod build_gen;
pub mod config_gen;
pub mod doc_gen;
mod naming;
pub mod proof_gen;
pub mod rust_gen;
pub mod target_gen;
pub mod test_gen;
pub mod wit_gen;
pub mod workspace_gen;

use spar_hir_def::instance::{ComponentInstanceIdx, SystemInstance};
use spar_hir_def::item_tree::ComponentCategory;

/// Which output format(s) to generate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    Rust,
    Wit,
    Both,
}

/// Which verification artifacts to generate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifyMode {
    All,
    Build,
    Test,
    Proof,
}

/// Configuration for code generation.
#[derive(Debug, Clone)]
pub struct CodegenConfig {
    /// Root component name (for naming the generated workspace).
    pub root_name: String,
    /// Output directory path.
    pub output_dir: String,
    /// Which format(s) to generate.
    pub format: OutputFormat,
    /// Which verification artifacts to generate.
    pub verify: Option<VerifyMode>,
    /// Whether to generate rivet design documents.
    pub rivet: bool,
    /// Dry-run mode: collect output but do not write files.
    pub dry_run: bool,
}

/// A single generated file.
#[derive(Debug, Clone)]
pub struct GeneratedFile {
    /// Relative path within the output directory.
    pub path: String,
    /// File content.
    pub content: String,
}

/// Result of code generation.
#[derive(Debug, Clone)]
pub struct CodegenOutput {
    /// All generated files.
    pub files: Vec<GeneratedFile>,
}

/// A hard code-generation failure: the model asks for something codegen refuses
/// to emit — chiefly a data type that cannot be encoded without heap allocation
/// (violating the no_alloc guarantee). Codegen fails rather than silently
/// emitting an allocating `list<u8>`. REQ-CODEGEN-WIT-RECORDS-001 (#319).
#[derive(Debug, Clone)]
pub struct CodegenError {
    /// One message per offending field/type; all are reported, not just the first.
    pub errors: Vec<String>,
}

impl std::fmt::Display for CodegenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(
            f,
            "codegen refused to generate ({} error(s)):",
            self.errors.len()
        )?;
        for e in &self.errors {
            writeln!(f, "  - {e}")?;
        }
        Ok(())
    }
}

impl std::error::Error for CodegenError {}

/// The lifecycle entry points a generated component exposes, derived from a
/// thread's AADL `Dispatch_Protocol`.
///
/// Per the REQ-CODEGEN-WIT-RECORDS-001 design decision (#319): a **Periodic**
/// thread runs a single `compute` every period, so it exposes only that entry
/// point; every other protocol (Sporadic / Aperiodic / Timed / Hybrid /
/// Background) gets the full `initialize` / `compute` / `finalize` lifecycle.
///
/// This is the single source of truth shared by `wit_gen` (which emits these as
/// `world` exports) and `rust_gen` (which emits them as the component trait and
/// the `wit-bindgen` `Guest` impl) so the two artifacts cannot drift.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lifecycle {
    /// Periodic dispatch: a single `compute` entry point.
    ComputeOnly,
    /// Non-periodic dispatch: `initialize`, `compute`, `finalize`.
    Full,
}

impl Lifecycle {
    /// The lifecycle entry-point method names, in call order. These are the
    /// exact identifiers emitted as WIT world exports (`{thread}-{method}`) and
    /// as Rust trait / `Guest` methods (`{method}`), so both sides stay aligned.
    pub fn methods(self) -> &'static [&'static str] {
        match self {
            Lifecycle::ComputeOnly => &["compute"],
            Lifecycle::Full => &["initialize", "compute", "finalize"],
        }
    }
}

/// Map an AADL `Dispatch_Protocol` value to the lifecycle a generated component
/// exposes. Comparison is case-insensitive; an unset or unrecognized protocol
/// is treated as non-periodic (the conservative full lifecycle). See
/// [`Lifecycle`].
pub fn lifecycle_for(dispatch: &str) -> Lifecycle {
    if dispatch.trim().eq_ignore_ascii_case("Periodic") {
        Lifecycle::ComputeOnly
    } else {
        Lifecycle::Full
    }
}

/// Read a thread instance's `Dispatch_Protocol`, trying the property namespaces
/// AADL models use in practice (canonical `Thread_Properties`, plus the
/// `Timing_Properties` / `Deployment_Properties` / unqualified forms real models
/// and our benches emit). Defaults to `"Periodic"` when unset — the AS5506
/// default dispatch protocol.
pub fn dispatch_protocol(inst: &SystemInstance, idx: ComponentInstanceIdx) -> String {
    let props = inst.properties_for(idx);
    props
        .get("Thread_Properties", "Dispatch_Protocol")
        .or_else(|| props.get("Timing_Properties", "Dispatch_Protocol"))
        .or_else(|| props.get("Deployment_Properties", "Dispatch_Protocol"))
        .or_else(|| props.get("", "Dispatch_Protocol"))
        .unwrap_or("Periodic")
        .to_string()
}

/// Extract timing properties from a component instance's property map.
///
/// Returns (period_ps, deadline_ps, wcet_ps) in picoseconds, or None for each
/// property that is not set.
pub fn extract_timing(
    inst: &SystemInstance,
    idx: ComponentInstanceIdx,
) -> (Option<u64>, Option<u64>, Option<u64>) {
    let props = inst.properties_for(idx);

    let period = props
        .get("Timing_Properties", "Period")
        .or_else(|| props.get("", "Period"))
        .and_then(parse_time_to_ps);

    let deadline = props
        .get("Timing_Properties", "Deadline")
        .or_else(|| props.get("", "Deadline"))
        .and_then(parse_time_to_ps);

    let wcet = props
        .get("Timing_Properties", "Compute_Execution_Time")
        .or_else(|| props.get("", "Compute_Execution_Time"))
        .and_then(parse_time_range_max_to_ps);

    (period, deadline, wcet)
}

/// Parse a time value string (e.g., "10 ms", "500 us") to picoseconds.
fn parse_time_to_ps(s: &str) -> Option<u64> {
    let s = s.trim();
    // Try to parse "number unit" format
    let parts: Vec<&str> = s.split_whitespace().collect();
    if parts.len() == 2 {
        let num: f64 = parts[0].parse().ok()?;
        let multiplier = time_unit_to_ps(parts[1])?;
        Some((num * multiplier as f64) as u64)
    } else {
        // Try bare number (assume ms)
        let num: f64 = s.parse().ok()?;
        Some((num * 1_000_000_000.0) as u64) // default ms
    }
}

/// Parse a time range value, extracting the max (WCET).
/// Format: "min .. max" or just a single value.
fn parse_time_range_max_to_ps(s: &str) -> Option<u64> {
    let s = s.trim();
    if let Some((_min, max)) = s.split_once("..") {
        parse_time_to_ps(max.trim())
    } else {
        parse_time_to_ps(s)
    }
}

/// Convert a time unit string to its value in picoseconds.
fn time_unit_to_ps(unit: &str) -> Option<u64> {
    match unit.to_lowercase().as_str() {
        "ps" => Some(1),
        "ns" => Some(1_000),
        "us" | "\u{00b5}s" => Some(1_000_000),
        "ms" => Some(1_000_000_000),
        "sec" | "s" => Some(1_000_000_000_000),
        "min" => Some(60 * 1_000_000_000_000),
        "hr" => Some(3600 * 1_000_000_000_000),
        _ => None,
    }
}

/// Format picoseconds as a human-readable time string.
fn format_time_ps(ps: u64) -> String {
    if ps >= 1_000_000_000_000 {
        format!("{} sec", ps / 1_000_000_000_000)
    } else if ps >= 1_000_000_000 {
        format!("{} ms", ps / 1_000_000_000)
    } else if ps >= 1_000_000 {
        format!("{} us", ps / 1_000_000)
    } else if ps >= 1_000 {
        format!("{} ns", ps / 1_000)
    } else {
        format!("{} ps", ps)
    }
}

/// Maximum length for generated identifiers.
///
/// Prevents excessively long identifiers from propagating into generated
/// Rust, WIT, Lean4, TOML, and Bazel files.
const MAX_IDENT_LEN: usize = 64;

/// Rust keywords (2021 edition + `async`/`await`/`dyn`).
///
/// If a sanitized identifier matches one of these, we suffix it with `_`
/// so the generated code remains valid Rust.
const RUST_KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
    "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type",
    "unsafe", "use", "where", "while",
];

/// Sanitize a name for use as a Rust/WIT/Lean identifier.
///
/// Applies the following safety checks in order:
/// 1. Replace non-alphanumeric/underscore characters with `_`
/// 2. Lowercase the result
/// 3. Trim leading/trailing underscores
/// 4. If the result is empty, return `"unnamed"`
/// 5. If the result starts with a digit, prefix with `_`
/// 6. If the result is a Rust keyword, suffix with `_`
/// 7. Truncate to [`MAX_IDENT_LEN`] characters
fn sanitize_ident(name: &str) -> String {
    let mut s = name
        .replace(|c: char| !c.is_alphanumeric() && c != '_', "_")
        .trim_matches('_')
        .to_lowercase();

    // Empty after sanitization (e.g. input was "..." or "")
    if s.is_empty() {
        return "unnamed".to_string();
    }

    // Identifiers must not start with a digit
    if s.starts_with(|c: char| c.is_ascii_digit()) {
        s.insert(0, '_');
    }

    // Escape Rust keywords by appending `_`
    if RUST_KEYWORDS.contains(&s.as_str()) {
        s.push('_');
    }

    // Truncate to maximum length
    if s.len() > MAX_IDENT_LEN {
        s.truncate(MAX_IDENT_LEN);
        // Ensure we don't end mid-character (all chars are ASCII after lowercasing,
        // but guard anyway)
        while !s.is_char_boundary(s.len()) {
            s.pop();
        }
    }

    s
}

/// Convert a snake/kebab/dot name to PascalCase.
///
/// Applies the same safety invariants as [`sanitize_ident`]: empty names
/// become `Unnamed`, digit-leading names are prefixed with `_`, Rust
/// keywords are suffixed with `_`, and length is capped at [`MAX_IDENT_LEN`].
fn to_pascal_case(s: &str) -> String {
    let mut result: String = s
        .split(['_', '-', '.'])
        .filter(|seg| !seg.is_empty())
        .map(|seg| {
            let mut chars = seg.chars();
            match chars.next() {
                None => String::new(),
                Some(c) => c.to_uppercase().to_string() + &chars.as_str().to_lowercase(),
            }
        })
        .collect();

    // Empty after conversion
    if result.is_empty() {
        return "Unnamed".to_string();
    }

    // PascalCase identifiers must not start with a digit
    if result.starts_with(|c: char| c.is_ascii_digit()) {
        result.insert(0, '_');
    }

    // Keyword check (PascalCase rarely collides, but `Self` is a keyword)
    if RUST_KEYWORDS.contains(&result.as_str()) {
        result.push('_');
    }

    // Truncate to maximum length
    if result.len() > MAX_IDENT_LEN {
        result.truncate(MAX_IDENT_LEN);
        while !result.is_char_boundary(result.len()) {
            result.pop();
        }
    }

    result
}

/// Collect all thread instances bound to a given processor.
///
/// Looks at `Deployment_Properties::Actual_Processor_Binding` on each thread
/// to see if it references the given processor. If no binding properties exist,
/// falls back to collecting all threads that are children of processes under
/// the processor's parent system.
fn threads_for_processor(
    inst: &SystemInstance,
    proc_idx: ComponentInstanceIdx,
) -> Vec<ComponentInstanceIdx> {
    let proc_comp = inst.component(proc_idx);
    let proc_name = proc_comp.name.as_str();

    let mut bound_threads = Vec::new();

    for (idx, comp) in inst.all_components() {
        if comp.category != ComponentCategory::Thread {
            continue;
        }
        let props = inst.properties_for(idx);
        if let Some(binding) = props
            .get("Deployment_Properties", "Actual_Processor_Binding")
            .or_else(|| props.get("", "Actual_Processor_Binding"))
        {
            // By identity first (#498): resolved from the component that
            // declared the binding (REQ-AADL-REF-CONTEXT-001), so two
            // processors that share a name each get only their own threads.
            if let Some(bound) =
                spar_hir_def::overlay::actual_processor_binding_with_overlay(inst, idx, None)
            {
                if bound == proc_idx {
                    bound_threads.push(idx);
                }
                continue;
            }
            // Unresolved from the declarer: the name comparison below, as
            // before. Extract the reference target and compare the last component
            // against the processor name (case-insensitive). Using
            // extract_reference_target avoids substring false-positives
            // (e.g. "CPU" matching "CPU_hot_spare").
            if let Some(target) =
                spar_analysis::property_accessors::extract_reference_target(binding)
            {
                // The target may be a qualified path like "parent.cpu"; compare
                // just the last segment against the processor name.
                let last_segment = target.rsplit('.').next().unwrap_or(target);
                if last_segment.eq_ignore_ascii_case(proc_name) {
                    bound_threads.push(idx);
                }
            } else if binding.eq_ignore_ascii_case(proc_name) {
                // Fallback: bare name without reference(...) wrapper
                bound_threads.push(idx);
            }
        }
    }

    // If no explicit bindings found, collect all threads as a fallback
    if bound_threads.is_empty() {
        for (idx, comp) in inst.all_components() {
            if comp.category == ComponentCategory::Thread {
                bound_threads.push(idx);
            }
        }
    }

    bound_threads
}

/// Generate all code artifacts from an AADL instance model.
///
/// `scope` is the global scope the instance was built from; codegen resolves
/// data-type classifiers through it (e.g. to decompose a `data implementation`
/// into a WIT record — REQ-CODEGEN-WIT-RECORDS-001).
pub fn generate(
    inst: &SystemInstance,
    scope: &spar_hir_def::resolver::GlobalScope,
    config: &CodegenConfig,
) -> Result<CodegenOutput, CodegenError> {
    // Every file with the generator and instance it came from, so a
    // duplicate output path can name both sources (#543).
    let mut files: Vec<(GeneratedFile, String)> = Vec::new();
    let from = |generator: &str, idx: ComponentInstanceIdx| {
        format!("{generator} for {}", inst.component_instance_path(idx))
    };

    // Collect processes and threads
    let processes: Vec<_> = inst
        .all_components()
        .filter(|(_, c)| c.category == ComponentCategory::Process)
        .collect();

    let threads: Vec<_> = inst
        .all_components()
        .filter(|(_, c)| c.category == ComponentCategory::Thread)
        .collect();

    let processors: Vec<_> = inst
        .all_components()
        .filter(|(_, c)| c.category == ComponentCategory::Processor)
        .collect();

    // Generate WIT files
    if config.format == OutputFormat::Wit || config.format == OutputFormat::Both {
        for &(idx, _comp) in &processes {
            files.push((
                wit_gen::generate_wit(inst, scope, idx)?,
                from("wit_gen", idx),
            ));
        }
    }

    // Generate Rust files
    if config.format == OutputFormat::Rust || config.format == OutputFormat::Both {
        // The Rust structs carry the WIT record names, so a name two
        // classifiers claim is refused here too (#709 item 1c).
        for &(idx, _comp) in &processes {
            wit_gen::record_names(inst, scope, idx)?;
        }
        for &(idx, _comp) in &threads {
            files.push((
                rust_gen::generate_rust_component(inst, scope, idx),
                from("rust_gen", idx),
            ));
        }
        // Per process: the crate-local record `types` module (REQ-CODEGEN-WIT-
        // RECORDS-002, #319 item 3) and the WIT-binding crate root
        // (`crates/{proc}/src/lib.rs`) — the `wit_bindgen::generate!` + `impl
        // Guest` wiring that connects the WIT world to Rust and mod-wires the
        // per-thread component modules (REQ-CODEGEN-WIT-RECORDS-001/002, #319
        // items 3, 4 & 7). This replaces the placeholder lib.rs workspace_gen
        // used to emit.
        for &(idx, _comp) in &processes {
            files.push((
                rust_gen::generate_types_module(inst, scope, idx),
                from("rust_gen types", idx),
            ));
            files.push((
                rust_gen::generate_process_bindings(inst, scope, idx),
                from("rust_gen bindings", idx),
            ));
        }
    }

    // Generate config files. These are deployment TOML for the Rust
    // components, not interface definitions — `--format wit` must not
    // emit them (strict-filter semantics: `wit` yields only `.wit`).
    if config.format == OutputFormat::Rust || config.format == OutputFormat::Both {
        for &(idx, _comp) in &processes {
            files.push((
                config_gen::generate_config(inst, idx),
                from("config_gen", idx),
            ));
        }
    }

    // Generate test harnesses
    if let Some(verify) = config.verify
        && (verify == VerifyMode::All || verify == VerifyMode::Test)
    {
        for &(idx, _comp) in &threads {
            files.push((
                test_gen::generate_test_harness(inst, idx),
                from("test_gen", idx),
            ));
        }
    }

    // Generate build-time contract verification (REQ-CODEGEN-VERIFY-BUILD):
    // a model-derived aadl-contract.toml + a build.rs that fails compilation
    // when generated timing constants diverge from it. Rust-workspace only —
    // the Bazel path gets its verification via BUILD actions, not build.rs.
    if let Some(verify) = config.verify
        && (verify == VerifyMode::All || verify == VerifyMode::Build)
        && (config.format == OutputFormat::Rust || config.format == OutputFormat::Both)
    {
        let thread_idxs: Vec<_> = threads.iter().map(|&(idx, _)| idx).collect();
        files.push((
            build_gen::generate_contract_manifest(inst, &thread_idxs),
            "build_gen contract".to_string(),
        ));
        files.push((
            build_gen::generate_build_verifier(),
            "build_gen verifier".to_string(),
        ));
    }

    // Generate proof artifacts
    if let Some(verify) = config.verify
        && (verify == VerifyMode::All || verify == VerifyMode::Proof)
    {
        for &(proc_idx, _proc_comp) in &processors {
            files.push((
                proof_gen::generate_lean4_proof(inst, proc_idx),
                from("proof_gen lean", proc_idx),
            ));
            let thread_idxs = threads_for_processor(inst, proc_idx);
            for t_idx in &thread_idxs {
                files.push((
                    proof_gen::generate_kani_harness(inst, *t_idx),
                    from("proof_gen kani", *t_idx),
                ));
            }
        }
        // If no explicit processors, still generate per-thread Kani harnesses
        if processors.is_empty() {
            for &(idx, _comp) in &threads {
                files.push((
                    proof_gen::generate_kani_harness(inst, idx),
                    from("proof_gen kani", idx),
                ));
            }
        }
    }

    // Generate rivet design docs
    if config.rivet {
        for &(idx, _comp) in &processes {
            let (doc, verification) = doc_gen::generate_design_doc(inst, idx);
            files.push((doc, from("doc_gen design", idx)));
            files.push((verification, from("doc_gen verification", idx)));
        }
    }

    // Generate workspace files (Cargo.toml + BUILD.bazel). A Rust/Bazel
    // workspace is meaningless without Rust crates to build, so it is
    // emitted only for `--format rust` and `--format both`. Under
    // `--format wit` the output is strictly the `.wit` interface files.
    if config.format == OutputFormat::Rust || config.format == OutputFormat::Both {
        // The crate names from the one naming table every generator uses,
        // so the workspace members are the crates rust_gen writes (#543).
        let process_names: Vec<String> = naming::process_name_table(inst)
            .into_iter()
            .map(|(_, names)| names.crate_name)
            .collect();

        files.extend(
            workspace_gen::generate_workspace(&config.root_name, &process_names)
                .into_iter()
                .map(|f| (f, "workspace_gen".to_string())),
        );
    }

    check_unique_paths(&files)?;
    Ok(CodegenOutput {
        files: files.into_iter().map(|(file, _)| file).collect(),
    })
}

/// Refuse two generated files with one output path (#543).
///
/// Writing both would let the second silently overwrite the first, which is
/// how two processes named `app` lost one WIT file, one crate and one config
/// on disk. Paths are compared ignoring ASCII case, because a case-insensitive
/// filesystem (the macOS default) folds `App.wit` and `app.wit` into one
/// file. Every duplicate is reported, each naming both of its sources.
fn check_unique_paths(files: &[(GeneratedFile, String)]) -> Result<(), CodegenError> {
    let mut seen: std::collections::BTreeMap<String, (&str, &str)> =
        std::collections::BTreeMap::new();
    let mut errors = Vec::new();
    for (file, origin) in files {
        let key = file.path.to_ascii_lowercase();
        if let Some((first_path, first_origin)) = seen.get(&key) {
            errors.push(format!(
                "duplicate output path `{}`: written by {first_origin} (as \
                 `{first_path}`) and by {origin} (as `{}`); writing both would \
                 overwrite the first",
                file.path, file.path
            ));
        } else {
            seen.insert(key, (file.path.as_str(), origin.as_str()));
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(CodegenError { errors })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_time_values() {
        assert_eq!(parse_time_to_ps("10 ms"), Some(10_000_000_000));
        assert_eq!(parse_time_to_ps("500 us"), Some(500_000_000));
        assert_eq!(parse_time_to_ps("1 sec"), Some(1_000_000_000_000));
    }

    #[test]
    fn parse_time_range() {
        assert_eq!(
            parse_time_range_max_to_ps("1 ms .. 5 ms"),
            Some(5_000_000_000)
        );
        assert_eq!(parse_time_range_max_to_ps("10 ms"), Some(10_000_000_000));
    }

    #[test]
    fn format_time_values() {
        assert_eq!(format_time_ps(10_000_000_000), "10 ms");
        assert_eq!(format_time_ps(500_000_000), "500 us");
        assert_eq!(format_time_ps(1_000_000_000_000), "1 sec");
    }

    #[test]
    fn sanitize_ident_basic() {
        assert_eq!(sanitize_ident("Ctrl.Impl"), "ctrl_impl");
        assert_eq!(sanitize_ident("My-Thread"), "my_thread");
        assert_eq!(sanitize_ident("simple"), "simple");
    }

    #[test]
    fn sanitize_ident_empty_result() {
        assert_eq!(sanitize_ident(""), "unnamed");
        assert_eq!(sanitize_ident("..."), "unnamed");
        assert_eq!(sanitize_ident("___"), "unnamed");
        assert_eq!(sanitize_ident("---"), "unnamed");
        assert_eq!(sanitize_ident("@#$"), "unnamed");
    }

    #[test]
    fn sanitize_ident_digit_prefix() {
        assert_eq!(sanitize_ident("123thread"), "_123thread");
        assert_eq!(sanitize_ident("0start"), "_0start");
        assert_eq!(sanitize_ident("9x"), "_9x");
        // Embedded digits are fine
        assert_eq!(sanitize_ident("thread1"), "thread1");
        assert_eq!(sanitize_ident("a2b"), "a2b");
    }

    #[test]
    fn sanitize_ident_rust_keywords() {
        assert_eq!(sanitize_ident("type"), "type_");
        assert_eq!(sanitize_ident("fn"), "fn_");
        assert_eq!(sanitize_ident("struct"), "struct_");
        assert_eq!(sanitize_ident("mod"), "mod_");
        assert_eq!(sanitize_ident("impl"), "impl_");
        assert_eq!(sanitize_ident("self"), "self_");
        assert_eq!(sanitize_ident("async"), "async_");
        assert_eq!(sanitize_ident("await"), "await_");
        assert_eq!(sanitize_ident("dyn"), "dyn_");
        assert_eq!(sanitize_ident("pub"), "pub_");
        assert_eq!(sanitize_ident("use"), "use_");
        assert_eq!(sanitize_ident("let"), "let_");
        assert_eq!(sanitize_ident("match"), "match_");
        assert_eq!(sanitize_ident("return"), "return_");
        // Non-keyword similar names should be unaffected
        assert_eq!(sanitize_ident("types"), "types");
        assert_eq!(sanitize_ident("module"), "module");
    }

    #[test]
    fn sanitize_ident_truncation() {
        let long = "a".repeat(100);
        let result = sanitize_ident(&long);
        assert_eq!(result.len(), MAX_IDENT_LEN);
        assert_eq!(result, "a".repeat(MAX_IDENT_LEN));
    }

    #[test]
    fn sanitize_ident_keyword_after_sanitization() {
        // "TYPE" lowercases to "type" which is a keyword
        assert_eq!(sanitize_ident("TYPE"), "type_");
        // "FN" lowercases to "fn"
        assert_eq!(sanitize_ident("FN"), "fn_");
        // "Struct" lowercases to "struct"
        assert_eq!(sanitize_ident("Struct"), "struct_");
    }

    #[test]
    fn to_pascal_case_basic() {
        assert_eq!(to_pascal_case("ctrl_thread"), "CtrlThread");
        assert_eq!(to_pascal_case("my-component.impl"), "MyComponentImpl");
        assert_eq!(to_pascal_case("Sensor"), "Sensor");
    }

    #[test]
    fn to_pascal_case_empty_result() {
        assert_eq!(to_pascal_case(""), "Unnamed");
        assert_eq!(to_pascal_case("___"), "Unnamed");
        assert_eq!(to_pascal_case("..."), "Unnamed");
        assert_eq!(to_pascal_case("-_-."), "Unnamed");
    }

    #[test]
    fn to_pascal_case_digit_prefix() {
        assert_eq!(to_pascal_case("123_thread"), "_123Thread");
        assert_eq!(to_pascal_case("0start"), "_0start");
    }

    #[test]
    fn to_pascal_case_self_keyword() {
        // "Self" is a Rust keyword
        assert_eq!(to_pascal_case("Self"), "Self_");
        // Other PascalCase results that aren't keywords pass through
        assert_eq!(to_pascal_case("my_type"), "MyType");
    }

    #[test]
    fn to_pascal_case_truncation() {
        let long = (0..40)
            .map(|i| format!("seg{i}"))
            .collect::<Vec<_>>()
            .join("_");
        let result = to_pascal_case(&long);
        assert!(
            result.len() <= MAX_IDENT_LEN,
            "PascalCase result length {} exceeds max {}",
            result.len(),
            MAX_IDENT_LEN,
        );
    }

    #[test]
    fn processor_binding_exact_match_not_substring() {
        // Verify the extract_reference_target + last-segment comparison logic
        // that threads_for_processor uses to avoid substring false-positives.
        use spar_analysis::property_accessors::extract_reference_target;

        let proc_name = "CPU";

        // Should match: reference wraps exactly "CPU"
        let binding = "reference(CPU)";
        let target = extract_reference_target(binding).unwrap();
        let last = target.rsplit('.').next().unwrap_or(target);
        assert!(
            last.eq_ignore_ascii_case(proc_name),
            "reference(CPU) should match processor CPU"
        );

        // Should match: qualified path ending with "cpu"
        let binding = "reference(Top_impl.cpu)";
        let target = extract_reference_target(binding).unwrap();
        let last = target.rsplit('.').next().unwrap_or(target);
        assert!(
            last.eq_ignore_ascii_case(proc_name),
            "reference(Top_impl.cpu) should match processor CPU"
        );

        // Must NOT match: "CPU_hot_spare" is a different processor
        let binding = "reference(CPU_hot_spare)";
        let target = extract_reference_target(binding).unwrap();
        let last = target.rsplit('.').next().unwrap_or(target);
        assert!(
            !last.eq_ignore_ascii_case(proc_name),
            "reference(CPU_hot_spare) must NOT match processor CPU"
        );

        // Must NOT match: "MyCPU" is also different
        let binding = "reference(sys.MyCPU)";
        let target = extract_reference_target(binding).unwrap();
        let last = target.rsplit('.').next().unwrap_or(target);
        assert!(
            !last.eq_ignore_ascii_case(proc_name),
            "reference(sys.MyCPU) must NOT match processor CPU"
        );
    }

    // rivet: partially-verifies REQ-AADL-BINDING-CONSUMERS-001
    #[test]
    #[cfg_attr(miri, ignore = "parses via rowan — upstream rowan#192 UB under Miri")]
    fn each_same_named_processor_gets_exactly_its_own_thread() {
        // #498: two different processors named `cpu`, one thread each. By
        // name, each `cpu` collected BOTH threads; by identity, each gets the
        // one its binding resolves to — checked by instance path, which the
        // generated proof cannot show (both threads are `t`).
        let src = r#"package TwoCpu
public
  processor Cpu
  end Cpu;
  thread W
    properties
      Dispatch_Protocol => Periodic;
      Period => 10 ms;
      Deadline => 10 ms;
      Compute_Execution_Time => 6 ms .. 6 ms;
  end W;
  process P
  end P;
  process implementation P.impl
    subcomponents
      t : thread W;
  end P.impl;
  system Node
  end Node;
  system implementation Node.impl
    subcomponents
      cpu : processor Cpu;
      app : process P.impl;
    properties
      Actual_Processor_Binding => (reference (cpu)) applies to app.t;
  end Node.impl;
  system Top
  end Top;
  system implementation Top.impl
    subcomponents
      left : system Node.impl;
      right : system Node.impl;
  end Top.impl;
end TwoCpu;
"#;
        let db = spar_hir_def::HirDefDatabase::default();
        let sf = spar_base_db::SourceFile::new(&db, "two.aadl".to_string(), src.to_string());
        let tree = spar_hir_def::file_item_tree(&db, sf);
        let scope = spar_hir_def::resolver::GlobalScope::from_trees(vec![tree]);
        let inst = SystemInstance::instantiate(
            &scope,
            &spar_hir_def::name::Name::new("TwoCpu"),
            &spar_hir_def::name::Name::new("Top"),
            &spar_hir_def::name::Name::new("impl"),
        );
        let at = |path: &str| {
            inst.all_components()
                .map(|(i, _)| i)
                .find(|&i| inst.component_instance_path(i) == path)
                .unwrap_or_else(|| panic!("no {path}"))
        };
        for side in ["left", "right"] {
            let got = threads_for_processor(&inst, at(&format!("Top.impl/{side}/cpu")));
            assert_eq!(got, vec![at(&format!("Top.impl/{side}/app/t"))], "{side}");
        }
    }

    // ── #543: no two generated files share an output path ────────────

    fn file(path: &str) -> GeneratedFile {
        GeneratedFile {
            path: path.to_string(),
            content: String::new(),
        }
    }

    // rivet: verifies REQ-CODEGEN-OUTPUT-PATHS-UNIQUE-001
    #[test]
    fn duplicate_output_path_is_refused_naming_both_sources() {
        let files = vec![
            (
                file("wit/app.wit"),
                "wit_gen for Top.impl/left/app".to_string(),
            ),
            (
                file("config/app.toml"),
                "config_gen for Top.impl/left/app".to_string(),
            ),
            (
                file("wit/app.wit"),
                "wit_gen for Top.impl/right/app".to_string(),
            ),
        ];
        let err = check_unique_paths(&files).expect_err("duplicate must be refused");
        assert_eq!(err.errors.len(), 1, "{err}");
        let msg = &err.errors[0];
        assert!(msg.contains("`wit/app.wit`"), "{msg}");
        assert!(msg.contains("wit_gen for Top.impl/left/app"), "{msg}");
        assert!(msg.contains("wit_gen for Top.impl/right/app"), "{msg}");

        // Distinct paths pass.
        assert!(check_unique_paths(&files[..2]).is_ok());
    }

    // rivet: verifies REQ-CODEGEN-OUTPUT-PATHS-UNIQUE-001
    #[test]
    fn output_paths_differing_only_in_case_are_refused() {
        // A case-insensitive filesystem (the macOS default) writes these to
        // one file, so the second would silently overwrite the first.
        let files = vec![
            (file("wit/App.wit"), "first".to_string()),
            (file("wit/app.wit"), "second".to_string()),
        ];
        let err = check_unique_paths(&files).expect_err("case-only duplicate");
        assert!(err.errors[0].contains("first") && err.errors[0].contains("second"));
    }

    // rivet: verifies REQ-CODEGEN-OUTPUT-PATHS-UNIQUE-001
    #[test]
    fn generate_refuses_a_real_generator_collision() {
        // Identifiers are truncated to 64 characters, so two threads whose
        // names share their first 64 characters both map to one module file.
        // That is a collision no naming table removes; `generate` must fail
        // naming both threads instead of writing one file twice.
        let long = "a".repeat(64);
        let src = format!(
            "package Trunc\npublic\n  thread T\n  end T;\n  process P\n  end P;\n\
             process implementation P.impl\n    subcomponents\n      {long}x : thread T;\n\
             {long}y : thread T;\n  end P.impl;\n  system Top\n  end Top;\n\
             system implementation Top.impl\n    subcomponents\n      app : process P.impl;\n\
             end Top.impl;\nend Trunc;\n"
        );
        let db = spar_hir_def::HirDefDatabase::default();
        let sf = spar_base_db::SourceFile::new(&db, "t.aadl".to_string(), src);
        let tree = spar_hir_def::file_item_tree(&db, sf);
        let scope = spar_hir_def::resolver::GlobalScope::from_trees(vec![tree]);
        let inst = SystemInstance::instantiate(
            &scope,
            &spar_hir_def::name::Name::new("Trunc"),
            &spar_hir_def::name::Name::new("Top"),
            &spar_hir_def::name::Name::new("impl"),
        );
        let config = CodegenConfig {
            root_name: "trunc".to_string(),
            output_dir: "out".to_string(),
            format: OutputFormat::Rust,
            verify: None,
            rivet: false,
            dry_run: true,
        };
        let err = generate(&inst, &scope, &config).expect_err("collision must be refused");
        let msg = err.to_string();
        assert!(
            msg.contains(&format!("`crates/app/src/{long}.rs`")),
            "{msg}"
        );
        assert!(
            msg.contains(&format!("rust_gen for Top.impl/app/{long}x")),
            "{msg}"
        );
        assert!(
            msg.contains(&format!("rust_gen for Top.impl/app/{long}y")),
            "{msg}"
        );
    }
}
