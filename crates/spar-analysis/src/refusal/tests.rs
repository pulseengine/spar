use super::*;
use crate::lib_tests::instance_of;
use spar_hir_def::Name;

/// A thread `t` with the property association, and two things that were said
/// while the model was built, if `said`.
fn model(association: &str, said: bool) -> SystemInstance {
    let mut inst = instance_of(&format!(
        "package T\npublic\nthread W\nend W;\nprocess S\nend S;\n\
         process implementation S.i\nsubcomponents\n\
         t : thread W {{ {association}; }};\nend S.i;\nend T;\n"
    ));
    assert!(inst.diagnostics.is_empty(), "{:?}", inst.diagnostics);
    if said {
        inst.diagnostics = [
            ("a part is missing", vec!["S.i", "t"], false),
            ("nobody looked at it", vec!["S.i"], true),
        ]
        .into_iter()
        .map(|(message, path, not_checked)| InstanceDiagnostic {
            message: message.to_string(),
            path: path.into_iter().map(Name::new).collect(),
            not_checked,
        })
        .collect();
    }
    inst
}

#[test]
fn a_model_is_refused_for_what_is_missing_and_for_what_nobody_can_read() {
    const MISSING: &str = "error: a part is missing (at S.i/t)\n";
    let good = "Period => 10 ms";
    assert_eq!(refusal(&model(good, false)), None);
    assert_eq!(refusal(&model(good, true)).as_deref(), Some(MISSING));

    let bad = model("Period => 10", false);
    let values = property_values::check(&bad);
    assert_eq!(values.len(), 1, "{values:?}");
    let unread = format!("error: {} (at S.i/t)\n", values[0].message);
    assert_eq!(refusal(&bad), Some(unread.clone()));
    let both = refusal(&model("Period => 10", true));
    assert_eq!(both, Some(format!("{MISSING}{unread}")));
}

#[test]
fn what_was_not_checked_is_a_warning_and_no_reason_to_refuse() {
    let good = "Period => 10 ms";
    assert_eq!(not_checked(&model(good, false)), "");
    assert_eq!(
        not_checked(&model(good, true)),
        "warning: nobody looked at it (at S.i)\n"
    );
    let mut inst = model(good, true);
    inst.diagnostics.retain(|d| d.not_checked);
    assert_eq!(refusal(&inst), None);
}
