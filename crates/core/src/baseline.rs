//! A jar's fingerprint: what `verify` needs to tell later what changed in the jar, without
//! a copy of it. Hashes, names and findings by rule and value; no code.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::Limits;
use crate::diff::{self, Diff, Key};
use crate::report::*;
use crate::rules::RULES;
use crate::scan::{self, ClassPrint, Classes};
use crate::strings::hex_decode;

/// What a jar was when it was recorded, for `verify`. Made by `fingerprint`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fingerprint {
    pub file: FileInfo,
    pub plugins: Vec<PluginInfo>,
    pub libraries: Vec<Library>,
    pub nested: Vec<Nested>,
    /// A scan limit stopped part of the scan, so some of the jar has no hashes here.
    pub partial: bool,
    /// The file couldn't be opened as a zip, so only its own hash was kept.
    pub unreadable: bool,
    pub obfuscation: u32,
    /// Findings by rule and value.
    pub findings: Vec<Key>,
    /// Each class file by its path without `.class`, to the SHA-256 of what `diff` compares
    /// in it: the header and every method and field.
    pub classes: BTreeMap<String, String>,
    /// A class's location, when it isn't its path: the class file names another class.
    pub locations: BTreeMap<String, String>,
    /// Notable and High rules with evidence in each class, by location.
    pub class_rules: BTreeMap<String, Vec<String>>,
    /// The SHA-256 of every other file; a nested jar counts by the files inside it.
    pub files: BTreeMap<String, String>,
    /// Paths of the native programs and libraries among `files`.
    pub natives: Vec<String>,
}

/// Records a jar for `verify`. Never panics on bad input.
pub fn fingerprint(name: &str, bytes: &[u8], limits: &Limits) -> Fingerprint {
    let (r, c) = scan::run(name, bytes, limits, true);
    let hex = |h: &[u8; 32]| h.iter().map(|x| format!("{x:02x}")).collect::<String>();
    Fingerprint {
        unreadable: r.is_unreadable(),
        partial: r.partial,
        obfuscation: r.obfuscation.score,
        findings: r
            .findings
            .iter()
            .map(|f| Key {
                rule: f.rule.clone(),
                value: f.value.clone(),
            })
            .collect(),
        classes: c
            .code
            .iter()
            .map(|(k, p)| (k.clone(), hex(&class_hash(p))))
            .collect(),
        locations: c
            .code
            .iter()
            .filter(|(k, p)| **k != p.location)
            .map(|(k, p)| (k.clone(), p.location.clone()))
            .collect(),
        class_rules: c
            .rules
            .into_iter()
            .map(|(k, ids)| (k, ids.into_iter().map(String::from).collect()))
            .collect(),
        files: c.files.iter().map(|(k, h)| (k.clone(), hex(h))).collect(),
        natives: c.natives.into_iter().collect(),
        file: r.file,
        plugins: r.plugins,
        libraries: r.libraries,
        nested: r.nested,
    }
}

/// Compares a jar with its fingerprint, as `diff` compares two jars, leading with what the
/// jar adds. Only a hash of each class was kept, so a changed class lists no methods,
/// fields or calls; `diff` with a copy of the old jar shows those.
pub fn verify(old: &Fingerprint, name: &str, bytes: &[u8], limits: &Limits) -> Diff {
    let (new, classes) = scan::run(name, bytes, limits, true);
    let mut d = diff::diff(old.restore(), (new, hashed(classes)));
    for c in &mut d.code.changed_classes {
        c.header_changed = false;
    }
    // `diff`'s wording is about two jars; here one side is the baseline.
    for w in &mut d.warnings {
        match w.code.as_str() {
            "diff.same-version" => {
                w.message = w
                    .message
                    .replacen("both jars say they're", "the jar still says it's", 1)
                    .replacen(
                        "their code differs",
                        "its code differs from the baseline",
                        1,
                    );
            }
            "diff.partial" if w.message.starts_with("the old ") => {
                w.message = "the baseline was recorded from a partial scan, so this comparison may be missing changes".into();
            }
            _ => {}
        }
    }
    d
}

/// One hash of everything `diff` compares in a class, so two classes have the same hash
/// exactly when `diff` would find their code the same.
fn class_hash(p: &ClassPrint) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(p.header);
    for (tag, prints) in [(b'm', &p.methods), (b'f', &p.fields)] {
        for (name, print) in prints {
            h.update([tag]);
            h.update((name.len() as u64).to_le_bytes());
            h.update(name.as_bytes());
            h.update(print);
        }
    }
    h.update([u8::from(p.duplicate)]);
    h.finalize().into()
}

/// A class print reduced to the one hash a fingerprint keeps.
fn hashed_print(location: String, hash: [u8; 32]) -> ClassPrint {
    ClassPrint {
        location,
        header: hash,
        methods: BTreeMap::new(),
        fields: BTreeMap::new(),
        calls: BTreeSet::new(),
        duplicate: false,
    }
}

fn hashed(mut c: Classes) -> Classes {
    c.code = std::mem::take(&mut c.code)
        .into_iter()
        .map(|(k, p)| {
            let hash = class_hash(&p);
            (k, hashed_print(p.location, hash))
        })
        .collect();
    c
}

fn unhex(s: &str) -> Option<[u8; 32]> {
    hex_decode(s)?.try_into().ok()
}

impl Fingerprint {
    /// The scan this fingerprint was made from, as far as it kept it.
    fn restore(&self) -> (Report, Classes) {
        let rule = |id: &str| RULES.iter().find(|r| r.id == id);
        let findings = self
            .findings
            .iter()
            .map(|k| {
                let r = rule(&k.rule);
                Finding {
                    rule: k.rule.clone(),
                    severity: r.map_or(Severity::Info, |r| r.severity),
                    title: r.map_or_else(|| k.rule.clone(), |r| r.title.into()),
                    why: r.map_or_else(String::new, |r| r.why.into()),
                    legit_uses: r.map_or_else(String::new, |r| r.legit_uses.into()),
                    value: k.value.clone(),
                    evidence: Vec::new(),
                    evidence_total: 0,
                    reached: None,
                    path: Vec::new(),
                }
            })
            .collect();
        let warnings = if self.unreadable {
            vec![Warning {
                code: "zip.unreadable".into(),
                location: String::new(),
                message: "the file couldn't be opened as a zip when it was recorded".into(),
            }]
        } else {
            Vec::new()
        };
        let report = Report {
            schema_version: SCHEMA_VERSION,
            tool_version: env!("CARGO_PKG_VERSION").to_string(),
            file: self.file.clone(),
            partial: self.partial,
            plugins: self.plugins.clone(),
            libraries: self.libraries.clone(),
            nested: self.nested.clone(),
            obfuscation: Obfuscation {
                score: self.obfuscation,
                ..Obfuscation::default()
            },
            reachability: None,
            findings,
            warnings,
            stats: Stats::default(),
            disclaimer: DISCLAIMER.to_string(),
        };
        let code: BTreeMap<String, ClassPrint> = self
            .classes
            .iter()
            .filter_map(|(k, h)| {
                let at = self.locations.get(k).unwrap_or(k).clone();
                Some((k.clone(), hashed_print(at, unhex(h)?)))
            })
            .collect();
        // Rules this version doesn't have are left out.
        let rules: BTreeMap<String, BTreeSet<&'static str>> = self
            .class_rules
            .iter()
            .map(|(k, ids)| {
                (
                    k.clone(),
                    ids.iter().filter_map(|id| rule(id)).map(|r| r.id).collect(),
                )
            })
            .collect();
        let classes = Classes {
            names: code
                .values()
                .map(|p| p.location.clone())
                .chain(rules.keys().cloned())
                .collect(),
            rules,
            code,
            files: self
                .files
                .iter()
                .filter_map(|(k, h)| Some((k.clone(), unhex(h)?)))
                .collect(),
            natives: self.natives.iter().cloned().collect(),
        };
        (report, classes)
    }
}
