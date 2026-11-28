//! The key sets of `spar instance --format json` and `spar analyze --format
//! json`, as docs/contracts/spar-instance-json-v1.md lists them (#673).
//!
//! Every object is checked both ways: each always-present key is there, and
//! no key outside the documented set appears. A removed or renamed key fails
//! here and needs a `schema_version` bump; an added key fails here until the
//! contract and this test list it.

use std::collections::BTreeSet;
use std::process::Command;

const NODE_REQUIRED: &[&str] = &[
    "name",
    "category",
    "package",
    "type_name",
    "impl_name",
    "features",
    "connections",
    "children",
    "diagnostics",
];
const NODE_OPTIONAL: &[&str] = &["array_index", "properties", "typed_properties"];
const FEATURE_REQUIRED: &[&str] = &["name", "kind", "direction"];
const FEATURE_OPTIONAL: &[&str] = &["array_index", "properties", "typed_properties"];
const CONNECTION_REQUIRED: &[&str] = &["name", "kind", "is_bidirectional", "source", "destination"];
const CONNECTION_OPTIONAL: &[&str] = &["properties", "typed_properties"];
const DIAGNOSTIC_REQUIRED: &[&str] = &["severity", "message", "path", "analysis"];
const DIAGNOSTIC_OPTIONAL: &[&str] = &["data"];

fn spar_json(args: &[&str]) -> serde_json::Value {
    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/zwinger_profile");
    let out = Command::new(env!("CARGO_BIN_EXE_spar"))
        .args(args)
        .args([
            "--root",
            "Zwinger_Reference_Mesh::Mesh.TwoNodes",
            "--format",
            "json",
        ])
        .arg(dir.join("zwinger.aadl"))
        .arg(dir.join("zwinger_profile.aadl"))
        .arg(dir.join("reference_mesh.aadl"))
        .output()
        .expect("run spar");
    serde_json::from_slice(&out.stdout).expect("json")
}

fn keys(v: &serde_json::Value) -> BTreeSet<String> {
    v.as_object().expect("object").keys().cloned().collect()
}

fn check(what: &str, v: &serde_json::Value, required: &[&str], optional: &[&str]) {
    let k = keys(v);
    for r in required {
        assert!(k.contains(*r), "{what}: missing `{r}` in {k:?}");
    }
    for key in &k {
        assert!(
            required.contains(&key.as_str()) || optional.contains(&key.as_str()),
            "{what}: `{key}` is not in the v1 contract"
        );
    }
}

/// Walk an instance node and its subtree; returns the number of nodes.
fn check_node(v: &serde_json::Value) -> usize {
    check("instance node", v, NODE_REQUIRED, NODE_OPTIONAL);
    for f in v["features"].as_array().unwrap() {
        check("feature", f, FEATURE_REQUIRED, FEATURE_OPTIONAL);
    }
    for c in v["connections"].as_array().unwrap() {
        check("connection", c, CONNECTION_REQUIRED, CONNECTION_OPTIONAL);
    }
    1 + v["children"]
        .as_array()
        .unwrap()
        .iter()
        .map(check_node)
        .sum::<usize>()
}

fn check_diagnostics(v: &serde_json::Value) -> usize {
    let diags = v.as_array().unwrap();
    for d in diags {
        check(
            "analysis diagnostic",
            d,
            DIAGNOSTIC_REQUIRED,
            DIAGNOSTIC_OPTIONAL,
        );
    }
    diags.len()
}

#[test]
fn instance_json_is_the_root_node_plus_schema_version() {
    let v = spar_json(&["instance"]);
    assert_eq!(v["schema_version"], 1);
    let mut root = v.clone();
    root.as_object_mut().unwrap().remove("schema_version");
    let nodes = check_node(&root);
    assert!(
        nodes > 10,
        "the reference mesh has more than 10 instances, walked {nodes}"
    );
}

#[test]
fn instance_analyze_json_has_schema_version_instance_and_diagnostics() {
    let v = spar_json(&["instance", "--analyze"]);
    assert_eq!(
        keys(&v),
        ["schema_version", "instance", "diagnostics"]
            .map(String::from)
            .into()
    );
    assert_eq!(v["schema_version"], 1);
    check_node(&v["instance"]);
    assert!(check_diagnostics(&v["diagnostics"]) > 0);
}

#[test]
fn analyze_json_has_the_five_top_level_keys() {
    let v = spar_json(&["analyze"]);
    assert_eq!(
        keys(&v),
        [
            "schema_version",
            "root",
            "packages",
            "instance",
            "diagnostics"
        ]
        .map(String::from)
        .into()
    );
    assert_eq!(v["schema_version"], 1);
    assert_eq!(v["root"], "Zwinger_Reference_Mesh::Mesh.TwoNodes");
    check_node(&v["instance"]);
    assert!(check_diagnostics(&v["diagnostics"]) > 0);
}

#[test]
fn the_reference_mesh_exercises_the_optional_keys() {
    // Without these the both-ways check would never see an optional key, so
    // a renamed `properties` or `data` could pass unnoticed.
    let v = spar_json(&["analyze"]);
    let text = v.to_string();
    for k in ["\"properties\"", "\"typed_properties\"", "\"data\""] {
        assert!(
            text.contains(k),
            "{k} does not appear in the reference mesh output"
        );
    }
}
