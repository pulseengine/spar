//! `Transmission_Time` is a record: a fixed time for each transfer and one for
//! each byte. It belongs on the bus. REQ-ANALYSIS-TRANSFER-TIME-001.

use std::fs;
use std::process::Command;

/// Two threads on two processors; the flow between them takes 12 ms without
/// the bus and may take 30 ms. Connection `c` carries 100 bytes.
fn model(size: &str, bus: &str, top: &str) -> String {
    format!(
        r#"package O
public
  data D
    properties
      {size}
  end D;
  bus Net
    properties
      {bus}
  end Net;
  processor Cpu
    features n : requires bus access Net;
  end Cpu;
  thread Ta
    features o : out data port D;
    flows f : flow source o;
    properties
      Dispatch_Protocol => Periodic; Period => 10 ms; Compute_Execution_Time => 1 ms .. 1 ms;
  end Ta;
  thread Tb
    features i : in data port D;
    flows f : flow sink i;
    properties
      Dispatch_Protocol => Periodic; Period => 10 ms; Compute_Execution_Time => 1 ms .. 1 ms;
  end Tb;
  process Pa
    features o : out data port D;
    flows f : flow source o;
  end Pa;
  process implementation Pa.i
    subcomponents t : thread Ta;
    connections c : port t.o -> o;
    flows f : flow source t.f -> c -> o;
  end Pa.i;
  process Pb
    features i : in data port D;
    flows f : flow sink i;
  end Pb;
  process implementation Pb.i
    subcomponents t : thread Tb;
    connections c : port i -> t.i;
    flows f : flow sink i -> c -> t.f;
  end Pb.i;
  system S
  end S;
  system implementation S.i
    subcomponents
      a : process Pa.i; b : process Pb.i; ca : processor Cpu; cb : processor Cpu; net : bus Net; net2 : bus Net;
    connections
      na : bus access net -> ca.n; nb : bus access net -> cb.n;
      c : port a.o -> b.i;
    flows
      e : end to end flow a.f -> c -> b.f {{ Latency => 0 ms .. 30 ms; }};
    properties
      Actual_Processor_Binding => (reference (ca)) applies to a;
      Actual_Processor_Binding => (reference (cb)) applies to b;
      {top}
  end S.i;
end O;
"#
    )
}

const SIZE: &str = "Data_Size => 100 Bytes;";
const BIND: &str = "Actual_Connection_Binding => (reference (net)) applies to c;";
const UNUSED: &str = "Allowed_Connection_Type => (Sampled_Data_Connection);";

/// Whether spar passes the model, and what it prints.
fn analyze(name: &str, src: &str) -> (bool, String) {
    let dir = std::env::temp_dir().join(format!("spar-transfer-{}-{name}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let file = dir.join("o.aadl");
    fs::write(&file, src).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_spar"))
        .args(["analyze", "--root", "O::S.i"])
        .arg(&file)
        .output()
        .expect("spar runs");
    fs::remove_dir_all(&dir).unwrap();
    let text = String::from_utf8([out.stdout, out.stderr].concat()).unwrap();
    (out.status.success(), text)
}

/// The same, and the worst case in ms.
fn worst(name: &str, src: &str) -> (bool, f64, String) {
    let (ok, text) = analyze(name, src);
    let ms = text
        .split("latency: [2.000 ms .. ")
        .nth(1)
        .and_then(|t| t.split(' ').next()?.parse().ok());
    let ms = ms.unwrap_or_else(|| panic!("no latency: {text}"));
    (ok, ms, text)
}

/// `[Fixed => 1 ms .. {fixed} ms; PerByte => 1 us .. {byte} us;]`
fn record(fixed: u32, byte: u32) -> String {
    format!("Transmission_Time => [Fixed => 1 ms .. {fixed} ms; PerByte => 1 us .. {byte} us;];")
}

const UNSET: &str = "Transmission_Time or Inter_Processor_Overhead property is set";
const NO_SIZE: &str = "the time per byte (Transmission_Time) was not counted";

// rivet: verifies REQ-ANALYSIS-TRANSFER-TIME-001
#[test]
fn the_time_on_the_bus_counts() {
    // 5 ms and 100 times 10 us.
    let (ok, ms, text) = worst("bus", &model(SIZE, &record(5, 10), BIND));
    assert!(ok && ms == 18.0 && !text.contains(UNSET), "{text}");
    let (ok, ms, text) = worst("late", &model(SIZE, &record(50, 10), BIND));
    assert!(
        !ok && ms == 63.0 && text.contains("exceeds bound"),
        "{text}"
    );
    // spar reads one time as the whole transfer.
    let (ok, ms, text) = worst("one", &model(SIZE, "Transmission_Time => 5 ms;", BIND));
    assert!(ok && ms == 17.0, "{text}");
    // A connection that is not on the bus does not wait for it.
    let (ok, ms, text) = worst("unbound", &model(SIZE, &record(50, 10), ""));
    assert!(ok && ms == 12.0 && text.contains(UNSET), "{text}");
    let (ok, ms, text) = worst("none", &model(SIZE, UNUSED, BIND));
    assert!(ok && ms == 12.0 && text.contains(UNSET), "{text}");
}

// rivet: verifies REQ-ANALYSIS-TRANSFER-TIME-001
#[test]
fn a_connection_over_two_buses_takes_the_time_of_both() {
    let both = "Actual_Connection_Binding => (reference (net), reference (net2)) applies to c;";
    let (_, ms, text) = worst("both", &model(SIZE, &record(5, 10), both));
    assert!(ms == 24.0, "{text}");
}

// rivet: verifies REQ-ANALYSIS-TRANSFER-TIME-001
#[test]
fn the_longer_of_two_statements_about_one_transfer_counts() {
    for (name, on_top, ms) in [("top", 8, 21.0), ("under", 2, 18.0)] {
        let top = format!("{BIND} {}", record(on_top, 10));
        let (_, got, text) = worst(name, &model(SIZE, &record(5, 10), &top));
        assert!(got == ms, "{name}: {text}");
    }
    let (_, ms, text) = worst("only-top", &model(SIZE, UNUSED, &record(8, 10)));
    assert!(ms == 21.0, "{text}");
    // An overhead is no transfer: it comes on top.
    let top = format!("{BIND} SPAR_Properties::Inter_Processor_Overhead => 3 ms;");
    let (_, ms, text) = worst("overhead", &model(SIZE, &record(5, 10), &top));
    assert!(ms == 21.0, "{text}");
}

// rivet: verifies REQ-ANALYSIS-TRANSFER-TIME-001
#[test]
fn a_time_per_byte_needs_the_size_of_the_data() {
    let (_, ms, text) = worst("no-size", &model(UNUSED, &record(5, 10), BIND));
    assert!(ms == 17.0 && text.contains(NO_SIZE), "{text}");
    let (_, ms, text) = worst("no-size-top", &model(UNUSED, UNUSED, &record(5, 10)));
    assert!(ms == 17.0 && text.contains(NO_SIZE), "{text}");
    // Without a time per byte the size does not matter.
    let fixed = "Transmission_Time => [Fixed => 1 ms .. 5 ms; PerByte => 0 us .. 0 us;];";
    let (_, ms, text) = worst("no-byte", &model(UNUSED, fixed, BIND));
    assert!(ms == 17.0 && !text.contains(NO_SIZE), "{text}");
}

// rivet: verifies REQ-ANALYSIS-TRANSFER-TIME-001
#[test]
fn a_record_that_spar_cannot_read_is_an_error() {
    for (name, value, why) in [
        (
            "field",
            "[Fixed => 1 ms .. 5 ms; PerBit => 1 us .. 2 us;]",
            "it has a field 'PerBit'",
        ),
        (
            "missing",
            "[Fixed => 1 ms .. 5 ms;]",
            "it has no field 'PerByte'",
        ),
        (
            "unit",
            "[Fixed => 1 ms .. 5 msx; PerByte => 1 us .. 2 us;]",
            "in its field 'Fixed'",
        ),
    ] {
        let bus = format!("Transmission_Time => {value};");
        let (ok, _, text) = worst(name, &model(SIZE, &bus, BIND));
        assert!(!ok && text.contains(why), "{name}: {text}");
    }
}

// rivet: verifies REQ-ANALYSIS-TRANSFER-TIME-001
#[test]
fn a_time_on_the_bus_does_not_stand_for_the_times_of_the_threads() {
    let src = model(SIZE, &record(5, 10), BIND);
    let bare = src
        .replace(SIZE, UNUSED)
        .replace("Compute_Execution_Time => 1 ms .. 1 ms;", "");
    let bare = bare.replace("Period => 10 ms;", "");
    let (ok, text) = analyze("bare", &bare);
    assert!(!ok && text.contains("not computed"), "{text}");
    assert!(!text.contains(NO_SIZE), "{text}");
}
