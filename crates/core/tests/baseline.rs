//! `fingerprint` and `verify`: a jar compared with its fingerprint says what `diff` says
//! with the old jar, except what changed inside a class.

mod common;

use common::*;
use jarsnitch_core::{Diff, Fingerprint, Item, Limits, Severity};
use serde_json::{Value, json};

/// A fixture's fingerprint, after a round trip through JSON as in a baseline file.
fn print(name: &str) -> Fingerprint {
    let fp =
        jarsnitch_core::fingerprint(&format!("{name}.jar"), &fixture(name), &Limits::default());
    serde_json::from_str(&serde_json::to_string(&fp).unwrap()).unwrap()
}

fn verify(old: &str, new: &str) -> Diff {
    jarsnitch_core::verify(
        &print(old),
        &format!("{new}.jar"),
        &fixture(new),
        &Limits::default(),
    )
}

fn diff(old: &str, new: &str) -> Diff {
    let (a, b) = (fixture(old), fixture(new));
    jarsnitch_core::diff(
        &format!("{old}.jar"),
        &a,
        &format!("{new}.jar"),
        &b,
        &Limits::default(),
    )
}

/// Everything both comparisons have: findings by rule and value, since a fingerprint keeps
/// no evidence, and changed classes without their methods, fields and calls.
fn outline(d: &Diff) -> Value {
    let items = |items: &[Item]| -> Vec<Value> {
        items
            .iter()
            .map(|i| match i {
                Item::Finding { finding } => json!([finding.rule, finding.value, finding.severity]),
                other => serde_json::to_value(other).unwrap(),
            })
            .collect()
    };
    let c = &d.code;
    json!({
        "added": items(&d.added),
        "removed": items(&d.removed),
        "changed": serde_json::to_value(&d.changed).unwrap(),
        "unchanged": serde_json::to_value(&d.unchanged).unwrap(),
        "same_code": d.same_code(),
        "obfuscation": [d.obfuscation.old, d.obfuscation.new],
        "warnings": d.warnings.iter().map(|w| &w.code).collect::<Vec<_>>(),
        "changed_classes": c.changed_classes.iter().map(|x| json!([x.class, x.severity, x.rules_added])).collect::<Vec<_>>(),
        "added_classes": c.added_classes,
        "removed_classes": c.removed_classes,
        "unchanged_classes": c.unchanged_classes,
        "files": [c.added_files, c.removed_files, c.changed_files],
    })
}

#[test]
fn verify_says_what_diff_says() {
    let names = fixture_names();
    let mut pairs: Vec<(String, String)> = names
        .windows(2)
        .flat_map(|w| [(w[0].clone(), w[1].clone()), (w[1].clone(), w[0].clone())])
        .collect();
    pairs.extend(names.iter().map(|n| (n.clone(), n.clone())));
    for v in ["diff", "inject", "sample"] {
        pairs.push((format!("{v}-v1"), format!("{v}-v2")));
        pairs.push((format!("{v}-v2"), format!("{v}-v1")));
    }
    for (old, new) in pairs {
        assert_eq!(
            outline(&verify(&old, &new)),
            outline(&diff(&old, &new)),
            "{old} -> {new}"
        );
    }
}

#[test]
fn a_jar_matches_its_own_fingerprint() {
    for name in fixture_names() {
        let d = verify(&name, &name);
        assert!(
            d.added.is_empty() && d.removed.is_empty() && d.changed.is_empty(),
            "{name}"
        );
        assert!(
            d.same_code() && d.warnings.is_empty(),
            "{name}: {:?}",
            d.code
        );
    }
}

#[test]
fn code_added_to_an_existing_class() {
    // inject-v2 is inject-v1 with a method added to Main that loads code, called from
    // onEnable, and the same version: what a jar rewritten on disk looks like.
    let d = verify("inject-v1", "inject-v2");
    assert!(!d.same_code() && d.adds_high());
    let [main] = &d.code.changed_classes[..] else {
        panic!("{:?}", d.code)
    };
    assert_eq!(main.class, "fixture/Main");
    assert_eq!(main.severity, Severity::High);
    assert_eq!(main.rules_added, ["code.load", "corr.download-and-run"]);
    // Only a hash of each class is kept.
    assert!(main.methods_added.is_empty() && main.calls_added.is_empty() && !main.header_changed);
    let [w] = &d.warnings[..] else {
        panic!("{:?}", d.warnings)
    };
    assert_eq!(w.code, "diff.same-version");
    assert_eq!(
        w.message,
        "the jar still says it's version 2.0.0, but its code differs from the baseline"
    );
}

#[test]
fn a_rezipped_jar_has_the_same_code() {
    let (class, desc) = (tiny_class(), b"name: X\nversion: 1.0\nmain: a.B\n");
    let old = zip(&[("plugin.yml", desc), ("a/B.class", &class)], false);
    // Other order, deflated and signed.
    let new = zip(
        &[
            ("a/B.class", &class),
            ("META-INF/X.SF", b"sig"),
            ("plugin.yml", desc),
        ],
        true,
    );
    let fp = jarsnitch_core::fingerprint("x.jar", &old, &Limits::default());
    let d = jarsnitch_core::verify(&fp, "x.jar", &new, &Limits::default());
    assert_ne!(d.old.file.sha256, d.new.file.sha256);
    assert!(
        d.same_code() && d.added.is_empty() && d.code.changed_files.is_empty(),
        "{:?}",
        d.code
    );
}

#[test]
fn an_unreadable_file_is_recorded_by_its_hash() {
    let fp = jarsnitch_core::fingerprint("broken.jar", b"not a zip", &Limits::default());
    assert!(fp.unreadable && fp.classes.is_empty());
    assert_eq!(fp.file.size, 9);
    let d = jarsnitch_core::verify(
        &fp,
        "broken.jar",
        &fixture("benign-plugin"),
        &Limits::default(),
    );
    assert!(d.is_unreadable());
}
