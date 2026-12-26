//! Every value of a few small models is changed once, and spar must notice:
//! 1. a value nobody can read gives an error that names the property;
//! 2. the same value written in another way gives the same findings;
//! 3. a value 1,000 times as large changes at least one finding, except at the
//!    places in [`NO_EFFECT`].
//!
//! The models end in `.aadl.txt`: they are test inputs that use property sets
//! only spar knows, not examples to open in another tool.
//!
//! The questions go to `spar analyze`, which must also end with a failure for 1.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

struct Assoc {
    name: String,
    /// Byte ranges of the name and of the value in the source.
    name_at: (usize, usize),
    value_at: (usize, usize),
}

/// The property associations of a model without comments that hold `=>`.
fn associations(src: &str) -> Vec<Assoc> {
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == ':';
    let mut found = Vec::new();
    for (at, _) in src.match_indices("=>") {
        let head = src[..at].trim_end();
        let start = head.rfind(|c| !word(c)).map_or(0, |i| i + 1);
        let from = at + 2 + (src[at + 2..].len() - src[at + 2..].trim_start().len());
        let end = from + src[from..].find(';').expect("an association ends with ;");
        let end = src[from..end].find(" applies to").map_or(end, |i| from + i);
        found.push(Assoc {
            name: head[start..].to_string(),
            name_at: (start, head.len()),
            value_at: (from, end),
        });
    }
    found
}

fn put(src: &str, at: (usize, usize), new: &str) -> String {
    format!("{}{}{}", &src[..at.0], new, &src[at.1..])
}

/// `10 ms` as (10, "ms"), for a value that is one number.
fn number(value: &str) -> Option<(f64, &str)> {
    let (n, unit) = value.trim().split_once(' ').unwrap_or((value.trim(), ""));
    Some((n.parse().ok()?, unit.trim()))
}

fn each_number(value: &str, new: impl Fn(f64, &str) -> Option<String>) -> Option<String> {
    let parts: Option<Vec<_>> = value
        .split("..")
        .map(|p| number(p).and_then(|(n, u)| new(n, u)))
        .collect();
    Some(parts?.join(" .. "))
}

/// The findings, sorted, and whether the program ended with success.
fn findings(dir: &Path, name: &str, src: &str) -> (Vec<String>, bool) {
    let file = dir.join(format!("{name}.aadl"));
    std::fs::write(&file, src).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_spar"))
        .args(["analyze", "--root", "T::S.i"])
        .arg(&file)
        .output()
        .unwrap();
    let mut text = String::from_utf8(out.stdout).unwrap();
    text.push_str(&String::from_utf8(out.stderr).unwrap());
    let mut lines: Vec<String> = text
        .lines()
        .map(plain)
        .filter(|l| !l.trim().is_empty())
        .collect();
    lines.sort();
    (lines, out.status.success())
}

/// A line without colour codes.
fn plain(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(i) = rest.find('\u{1b}') {
        out.push_str(&rest[..i]);
        rest = rest[i..].split_once('m').map_or("", |(_, r)| r);
    }
    out + rest
}

const SETS: &[(&str, &str)] = &[
    ("Period", "Timing_Properties"),
    ("Deadline", "Timing_Properties"),
    ("Compute_Execution_Time", "Timing_Properties"),
    ("Execution_Time", "Timing_Properties"),
    ("Dispatch_Jitter", "Timing_Properties"),
    ("Latency", "Communication_Properties"),
    ("Transmission_Time", "Communication_Properties"),
    ("Data_Size", "Memory_Properties"),
    ("Code_Size", "Memory_Properties"),
    ("Memory_Size", "Memory_Properties"),
    ("Actual_Processor_Binding", "Deployment_Properties"),
    ("Actual_Memory_Binding", "Deployment_Properties"),
    ("Actual_Connection_Binding", "Deployment_Properties"),
];

/// Where a value 1,000 times as large rightly changes no finding, and why. A
/// place that is not here is a value an analysis lost; a place here that does
/// change a finding has to be taken out.
const NO_EFFECT: &[(&str, &str)] = &[
    (
        "arinc_partitions:14 Period",
        "the frame of the processor counts only for a partition without a Period of its own",
    ),
    (
        "handshake_component:11 Period",
        "the first thread of the flow waits for no sample, and it has no processor to load",
    ),
    (
        "handshake_component:39 Latency",
        "the flow takes 14 ms: it keeps a bound of 100 ms and one of 100 s",
    ),
    (
        "handshake_flow:11 Period",
        "the first thread of the flow waits for no sample, and it has no processor to load",
    ),
    (
        "interrupt:23 ISR_Priority",
        "every interrupt runs before every thread, and there is only this one",
    ),
    (
        "memory_map:6 Memory_Size",
        "nothing is placed in this memory; `spar emit` prints the size",
    ),
    (
        "memory_map:10 Memory_Size",
        "nothing is placed in this memory; `spar emit` prints the size",
    ),
    (
        "network_latency:22 Compute_Execution_Time",
        "this sender is not on the flow, and a device loads no processor",
    ),
];

#[test]
fn spar_notices_every_changed_value() {
    let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/spoiled_values");
    let dir = std::env::temp_dir().join(format!("spar-spoil-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut asked: BTreeMap<&str, usize> = BTreeMap::new();
    let mut missed: BTreeMap<&str, Vec<String>> = BTreeMap::new();

    let mut files: Vec<_> = std::fs::read_dir(models)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "txt"))
        .collect();
    files.sort();
    for file in &files {
        let model = file.file_name().unwrap().to_str().unwrap();
        let model = model.strip_suffix(".aadl.txt").unwrap();
        let src: String = std::fs::read_to_string(file)
            .unwrap()
            .lines()
            .map(|l| l.split("--").next().unwrap().to_string() + "\n")
            .collect();
        let (base, _) = findings(&dir, "base", &src);
        for a in associations(&src) {
            let value = &src[a.value_at.0..a.value_at.1];
            let short = a.name.rsplit("::").next().unwrap();
            let line = src[..a.name_at.0].lines().count();
            let mut ask =
                |question: &'static str, new: String, ok: &dyn Fn(&[String], bool) -> bool| {
                    *asked.entry(question).or_default() += 1;
                    let (got, success) = findings(&dir, "changed", &new);
                    if !ok(&got, success) {
                        let errors =
                            |l: &[String]| l.iter().filter(|l| l.contains("[ERROR]")).count();
                        let end = if success && errors(&base) > 0 {
                            "HIDES the error of the model"
                        } else if errors(&base) == 0 && got == base {
                            "no word at all"
                        } else if !got.iter().any(|l| {
                            !base.contains(l) && !l.contains("[INFO]") && l.contains(short)
                        }) {
                            "no warning names it"
                        } else {
                            "only a warning"
                        };
                        missed
                            .entry(question)
                            .or_default()
                            .push(format!("{model}:{line} {short} ({end})"));
                    }
                };
            let named = |got: &[String], success: bool| {
                !success && got.iter().any(|l| l.contains("ERROR") && l.contains(short))
            };
            let same = |got: &[String], _: bool| got == base;
            let differs = |got: &[String], _: bool| got != base;

            // 1. Nobody can read it.
            if let Some(v) = each_number(value, |n, u| (!u.is_empty()).then(|| format!("{n} {u}x")))
            {
                ask("1a unknown unit", put(&src, a.value_at, &v), &named);
                ask(
                    "1b unit left out",
                    put(
                        &src,
                        a.value_at,
                        &each_number(value, |n, _| Some(n.to_string())).unwrap(),
                    ),
                    &named,
                );
            }
            ask(
                "1c another kind of value",
                put(&src, a.value_at, "\"spoiled\""),
                &named,
            );
            ask(
                "1d constant that does not exist",
                put(&src, a.value_at, "Nosuch::Value"),
                &named,
            );
            if value.contains("reference (") {
                ask(
                    "1e reference to nothing",
                    put(&src, a.value_at, "(reference (nosuch))"),
                    &named,
                );
            }

            // 2. The same value, written in another way.
            let smaller = each_number(value, |n, u| match u {
                "ms" => Some(format!("{} us", n * 1000.0)),
                "KByte" => Some(format!("{} Bytes", n * 1024.0)),
                "kg" => Some(format!("{}.0 g", n * 1000.0)),
                _ => None,
            });
            if let Some(v) = smaller {
                ask("2a smaller unit", put(&src, a.value_at, &v), &same);
            }
            if let Some((_, unit @ ("ms" | "KByte"))) = number(value) {
                let ty = if unit == "ms" { "Time" } else { "Size" };
                let set = format!("property set K is\n  V : constant {ty} => {value};\nend K;\n");
                let new = put(&src, a.value_at, "K::V").replacen("with ", "with K, ", 1);
                ask("2b property constant", set + &new, &same);
            }
            if let Some((_, set)) = SETS.iter().find(|(p, _)| *p == a.name) {
                ask(
                    "2c name with its set",
                    put(&src, a.name_at, &format!("{set}::{}", a.name)),
                    &same,
                );
            }
            if value.starts_with("(reference") {
                ask(
                    "2d added with +=>",
                    put(&src, (a.name_at.1, a.value_at.0), " +=> "),
                    &same,
                );
            }

            // 3. A value 1,000 times as large.
            if let Some(v) = each_number(value, |n, u| {
                Some(if value.contains('.') && !value.contains("..") {
                    format!("{}.0 {u}", n * 1000.0)
                } else {
                    format!("{} {u}", n * 1000.0)
                })
            }) {
                ask("3 a much larger value", put(&src, a.value_at, &v), &differs);
            }
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();

    // The counts are part of the test: a model or a question that is gone
    // would otherwise pass as one without a miss.
    assert_eq!(files.len(), 14);
    let counts: Vec<_> = asked.values().copied().collect();
    assert_eq!(
        counts,
        [74, 74, 114, 114, 14, 64, 53, 62, 14, 79],
        "{asked:?}"
    );

    let places = missed.remove("3 a much larger value").unwrap_or_default();
    let place = |line: &String| line.split(" (").next().unwrap().to_string();
    let mut places: Vec<_> = places.iter().map(place).collect();
    places.sort();
    let mut expected: Vec<_> = NO_EFFECT.iter().map(|(p, _)| p.to_string()).collect();
    expected.sort();
    assert_eq!(places, expected, "a much larger value without effect");

    let mut report = String::new();
    for (q, n) in &asked {
        let m = missed.get(q).map_or(&[][..], |v| v);
        report += &format!("{q}: {} of {n} not noticed\n", m.len());
        for l in m {
            report += &format!("    {l}\n");
        }
    }
    assert!(missed.is_empty(), "{} models\n{report}", files.len());
}
