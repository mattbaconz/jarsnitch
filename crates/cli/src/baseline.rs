//! `jarsnitch baseline` records the jars in a folder. `jarsnitch verify` says later which of
//! them changed on disk, which are new and which are gone, and compares each changed jar
//! with what was recorded. Both are offline.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use jarsnitch_core::{Diff, Fingerprint, Limits, PluginInfo, RULES, Report, Severity};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{item_text, print_change, print_code, print_items, read_jars, runtime_files, to_json};

/// Where the baseline is kept unless `--file` says otherwise.
pub const DEFAULT_FILE: &str = "jarsnitch-baseline.json";

/// The format of the baseline file. A version that changes it bumps this.
const FORMAT: u32 = 1;

#[derive(Serialize, Deserialize)]
struct Baseline {
    baseline_version: u32,
    tool_version: String,
    /// When it was made, UTC.
    created: String,
    jars: Vec<Fingerprint>,
}

/// One jar, compared with the baseline.
#[derive(Serialize)]
struct Verified {
    /// The jar's file name; for `missing`, the name it had in the baseline.
    file: String,
    /// `unchanged`: the same bytes as when it was recorded.
    /// `changed`: different bytes under the same name; see `diff`.
    /// `replaced`: a file that isn't in the baseline, of a plugin with the same name as one
    /// that's gone (usually an update); see `was` and `diff`.
    /// `new`: not in the baseline; see `report`.
    /// `missing`: in the baseline, not here now.
    status: &'static str,
    plugin: Option<String>,
    version: Option<String>,
    /// With `replaced`: the file name in the baseline.
    was: Option<String>,
    /// With `changed` and `replaced`: what the jar adds, removes and changes since it was
    /// recorded. Changed classes list no methods: the baseline keeps one hash per class.
    diff: Option<Diff>,
    /// With `new`: the jar's scan.
    report: Option<Report>,
}

#[derive(Serialize)]
struct Output<'a> {
    baseline: About<'a>,
    jars: &'a [Verified],
}

#[derive(Serialize)]
struct About<'a> {
    file: &'a str,
    created: &'a str,
    tool_version: &'a str,
    jars: usize,
}

fn named(plugins: &[PluginInfo]) -> (Option<String>, Option<String>) {
    plugins
        .first()
        .map_or((None, None), |p| (p.name.clone(), p.version.clone()))
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

/// A file name two of the jars share: the baseline tells jars apart by name.
fn shared_name(jars: &[(String, Vec<u8>)]) -> Option<&str> {
    let mut seen = BTreeSet::new();
    jars.iter()
        .map(|(n, _)| n.as_str())
        .find(|n| !seen.insert(*n))
}

/// `jarsnitch <command>` for the same jars and baseline file.
fn same(command: &str, args: &[&String], file: &str) -> String {
    let paths: Vec<&str> = args.iter().map(|a| a.as_str()).collect();
    let mut cmd = format!("jarsnitch {command} {}", paths.join(" "));
    if file != DEFAULT_FILE {
        cmd.push_str(&format!(" --file {file}"));
    }
    cmd
}

/// `2026-11-28 09:12 UTC` from a baseline's `created`.
fn made(created: &str) -> String {
    format!(
        "{} UTC",
        created.get(..16).unwrap_or(created).replace('T', " ")
    )
}

/// Seconds since 1970 as `YYYY-MM-DDTHH:MM:SSZ`, by the days-to-civil algorithm.
fn utc(secs: u64) -> String {
    let (days, rem) = ((secs / 86_400) as i64, secs % 86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

fn load(file: &str) -> Result<Baseline, String> {
    let text = std::fs::read_to_string(file).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            format!("no baseline at {file}; make one with jarsnitch baseline <folder>")
        } else {
            format!("{file}: {e}")
        }
    })?;
    let base: Baseline = serde_json::from_str(&text)
        .map_err(|e| format!("{file} isn't a baseline this version of jarsnitch can read ({e})"))?;
    if base.baseline_version != FORMAT {
        return Err(format!(
            "{file} was made by jarsnitch {} in a format this version can't read; make a new one with jarsnitch baseline",
            base.tool_version
        ));
    }
    Ok(base)
}

/// Writes next to the file, then renames, so a failed write leaves the old baseline whole.
fn write(file: &str, base: &Baseline) -> std::io::Result<()> {
    let json = to_json(base).map_err(std::io::Error::other)?;
    let tmp = format!("{file}.tmp");
    std::fs::write(&tmp, json + "\n")?;
    std::fs::rename(&tmp, file)
}

pub fn baseline(args: &[&String], file: &str) -> ExitCode {
    let mut failed = false;
    let jars = read_jars(args, &mut failed);
    if failed || jars.is_empty() {
        esay!("error: {file} wasn't written: no jars to record, or one couldn't be read");
        return ExitCode::from(1);
    }
    if let Some(n) = shared_name(&jars) {
        esay!("error: two jars are named {n}; record each folder in its own baseline with --file");
        return ExitCode::from(1);
    }
    let limits = Limits::default();
    let base = Baseline {
        baseline_version: FORMAT,
        tool_version: env!("CARGO_PKG_VERSION").to_string(),
        created: utc(SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())),
        jars: jars
            .iter()
            .map(|(name, bytes)| jarsnitch_core::fingerprint(name, bytes, &limits))
            .collect(),
    };
    let replacing = Path::new(file).exists();
    if let Err(e) = write(file, &base) {
        esay!("error: {file}: {e}");
        return ExitCode::from(1);
    }
    say!(
        "Recorded {} jar{} in {file}{}:",
        base.jars.len(),
        if base.jars.len() == 1 { "" } else { "s" },
        if replacing {
            ", replacing the baseline that was there"
        } else {
            ""
        }
    );
    for fp in &base.jars {
        let (plugin, version) = named(&fp.plugins);
        let high = fp
            .findings
            .iter()
            .filter(|k| {
                RULES
                    .iter()
                    .any(|r| r.id == k.rule && r.severity == Severity::High)
            })
            .count();
        let mut notes = Vec::new();
        if fp.unreadable {
            notes.push("not a readable jar".to_string());
        }
        if fp.partial {
            notes.push("partial scan".to_string());
        }
        if high > 0 {
            notes.push(format!(
                "{high} High finding{}",
                if high == 1 { "" } else { "s" }
            ));
        }
        say!(
            "  {}  {}{}",
            fp.file.name,
            match (plugin, version) {
                (Some(p), Some(v)) => format!("{p} {v}"),
                (Some(p), None) => p,
                _ => "(no plugin name)".into(),
            },
            notes.iter().map(|n| format!(" · {n}")).collect::<String>()
        );
    }
    say!();
    say!(
        "Later, {} says whether any of these jars changed on disk.",
        same("verify", args, file)
    );
    say!(
        "The baseline records the jars as they are now, so record files you trust: jarsnitch check compares them with their official releases. Keep a copy where the server can't write."
    );
    ExitCode::SUCCESS
}

pub fn verify(args: &[&String], json: bool, file: &str) -> ExitCode {
    let base = match load(file) {
        Ok(b) => b,
        Err(e) => {
            esay!("error: {e}");
            return ExitCode::from(1);
        }
    };
    let mut failed = false;
    let jars = read_jars(args, &mut failed);
    if jars.is_empty() {
        return ExitCode::from(1);
    }
    if let Some(n) = shared_name(&jars) {
        esay!("error: two jars are named {n}; the baseline tells jars apart by name");
        return ExitCode::from(1);
    }
    let limits = Limits::default();
    let known: BTreeMap<&str, &Fingerprint> = base
        .jars
        .iter()
        .map(|f| (f.file.name.as_str(), f))
        .collect();
    let mut results = Vec::new();
    let mut fresh = Vec::new();
    for (name, bytes) in &jars {
        let Some(&fp) = known.get(name.as_str()) else {
            fresh.push((name, bytes, jarsnitch_core::scan(name, bytes, &limits)));
            continue;
        };
        let (plugin, version) = named(&fp.plugins);
        let same = fp.file.size == bytes.len() as u64 && fp.file.sha256 == sha256(bytes);
        let diff = (!same).then(|| jarsnitch_core::verify(fp, name, bytes, &limits));
        results.push(Verified {
            file: name.clone(),
            status: if same { "unchanged" } else { "changed" },
            plugin: diff.as_ref().map_or(plugin, |d| named(&d.new.plugins).0),
            version: diff.as_ref().map_or(version, |d| named(&d.new.plugins).1),
            was: None,
            diff,
            report: None,
        });
    }

    // An update usually comes with a new file name. A new jar and a missing one of the same
    // plugin, when no other jar here or gone has that name, are that plugin replaced.
    let present: BTreeSet<&str> = jars.iter().map(|(n, _)| n.as_str()).collect();
    let mut gone: Vec<&Fingerprint> = base
        .jars
        .iter()
        .filter(|f| !present.contains(f.file.name.as_str()))
        .collect();
    let key = |p: &[PluginInfo]| named(p).0.map(|n| n.to_lowercase());
    let mut names: BTreeMap<String, usize> = BTreeMap::new();
    for k in fresh.iter().filter_map(|(_, _, r)| key(&r.plugins)) {
        *names.entry(k).or_default() += 1;
    }
    for (name, bytes, report) in fresh {
        let (plugin, version) = named(&report.plugins);
        let k = key(&report.plugins);
        let was: Vec<usize> = (0..gone.len())
            .filter(|&i| k.is_some() && key(&gone[i].plugins) == k)
            .collect();
        let pair = match (&k, &was[..]) {
            (Some(k), [i]) if names[k] == 1 => Some(*i),
            _ => None,
        };
        results.push(match pair {
            Some(i) => {
                let fp = gone.remove(i);
                Verified {
                    file: name.clone(),
                    status: "replaced",
                    plugin,
                    version,
                    was: Some(fp.file.name.clone()),
                    diff: Some(jarsnitch_core::verify(fp, name, bytes, &limits)),
                    report: None,
                }
            }
            None => Verified {
                file: name.clone(),
                status: "new",
                plugin,
                version,
                was: None,
                diff: None,
                report: Some(report),
            },
        });
    }
    for fp in gone {
        let (plugin, version) = named(&fp.plugins);
        results.push(Verified {
            file: fp.file.name.clone(),
            status: "missing",
            plugin,
            version,
            was: None,
            diff: None,
            report: None,
        });
    }
    results.sort_by(|a, b| (a.status == "missing", &a.file).cmp(&(b.status == "missing", &b.file)));

    if json {
        let out = Output {
            baseline: About {
                file,
                created: &base.created,
                tool_version: &base.tool_version,
                jars: base.jars.len(),
            },
            jars: &results,
        };
        match to_json(&out) {
            Ok(s) => println!("{s}"),
            Err(e) => {
                esay!("error: {e}");
                return ExitCode::from(1);
            }
        }
    } else {
        for r in results.iter().filter(|r| r.status != "unchanged") {
            print_verified(r);
        }
        print_summary(&base, file, args, &results);
    }
    if results.iter().any(|r| r.status != "unchanged") {
        ExitCode::from(2)
    } else if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn plugin_line(plugin: &Option<String>, version: &Option<String>) {
    if let Some(p) = plugin {
        say!("{p} {}", version.as_deref().unwrap_or("?"));
    }
}

fn print_verified(r: &Verified) {
    match &r.was {
        Some(was) => say!("== {was} -> {} ==", r.file),
        None => say!("== {} ==", r.file),
    }
    match (&r.diff, &r.report) {
        (Some(d), _) => print_changed(r, d),
        (None, Some(rep)) => {
            plugin_line(&r.plugin, &r.version);
            say!("NEW: not in the baseline.");
            if rep.is_unreadable() {
                say!("  Not a readable jar.");
            } else {
                let count = |s| rep.findings.iter().filter(|f| f.severity == s).count();
                say!(
                    "  {} high · {} notable · {} info. jarsnitch scan shows them, and jarsnitch check compares the jar with its official release.",
                    count(Severity::High),
                    count(Severity::Notable),
                    count(Severity::Info)
                );
            }
            say!();
        }
        (None, None) => {
            plugin_line(&r.plugin, &r.version);
            say!("MISSING: in the baseline, not here now.");
            say!();
        }
    }
}

fn print_changed(r: &Verified, d: &Diff) {
    let (old, new) = (named(&d.old.plugins), named(&d.new.plugins));
    match (&old, &new) {
        ((Some(a), av), (Some(b), bv)) if a == b && av != bv => say!(
            "{a} {} -> {}",
            av.as_deref().unwrap_or("?"),
            bv.as_deref().unwrap_or("?")
        ),
        _ => plugin_line(&new.0, &new.1),
    }
    let short = |s: &str| s.get(..12).unwrap_or(s).to_string();
    let sha = format!(
        "sha256 {} -> {}",
        short(&d.old.file.sha256),
        short(&d.new.file.sha256)
    );
    if r.status == "replaced" {
        say!("REPLACED since the baseline by a file of the same plugin: {sha}");
    } else {
        say!("CHANGED since the baseline: {sha}");
    }
    if d.is_unreadable() {
        let then = d.old.warnings.iter().any(|w| w.code == "zip.unreadable");
        say!(
            "  {}",
            if then {
                "It wasn't a readable jar when it was recorded, so there's nothing to compare."
            } else {
                "It isn't a readable jar any more."
            }
        );
        say!();
        return;
    }
    for w in &d.warnings {
        say!("WARNING: {}", w.message);
    }
    if !d.changed.is_empty() {
        say!("Changes:");
        for c in &d.changed {
            print_change(c);
        }
    }
    say!();
    print_items("This jar ADDS", "New", &d.added);
    if !d.removed.is_empty() {
        say!("This jar REMOVES:");
        for i in &d.removed {
            say!("  {:<8} {}", i.severity().label(), item_text(i, "Removed"));
        }
        say!();
    }
    print_code(d);
    let read = runtime_files(&d.code);
    if !read.is_empty() {
        say!(
            "The server or Java reads {}: it sets commands, permissions or what loads.",
            crate::capped(&read, 4)
        );
        say!();
    }
}

fn print_summary(base: &Baseline, file: &str, args: &[&String], results: &[Verified]) {
    let n = |s: &str| results.iter().filter(|r| r.status == s).count();
    let total = results.len();
    if n("unchanged") == total {
        say!(
            "{} match{} the baseline in {file}, made {}.",
            if total == 1 {
                "The jar".to_string()
            } else {
                format!("All {total} jars")
            },
            if total == 1 { "es" } else { "" },
            made(&base.created)
        );
    } else {
        say!(
            "Since the baseline in {file}, made {}: {} unchanged · {} changed · {} replaced · {} new · {} missing",
            made(&base.created),
            n("unchanged"),
            n("changed"),
            n("replaced"),
            n("new"),
            n("missing")
        );
        say!(
            "If you made these changes, record them with {}.",
            same("baseline", args, file)
        );
        if results.iter().any(|r| {
            r.diff
                .as_ref()
                .is_some_and(|d| !d.code.changed_classes.is_empty())
        }) {
            say!(
                "The baseline keeps hashes, not copies, so it can't show what changed inside a class. jarsnitch diff with a copy you trust shows that, and jarsnitch check compares a jar with its official release."
            );
        }
        if base.tool_version != env!("CARGO_PKG_VERSION") {
            say!(
                "The baseline was made by jarsnitch {}. Another version can find more or less in the same code, so some changes listed may come from that, not from the jars.",
                base.tool_version
            );
        }
    }
    say!(
        "Matching the baseline means a jar has the same bytes as when it was recorded; it isn't a check of what the code does. jarsnitch scan shows that."
    );
}

#[cfg(test)]
mod tests {
    #[test]
    fn utc_dates() {
        assert_eq!(super::utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(super::utc(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(super::utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(super::made("2026-11-28T09:12:44Z"), "2026-11-28 09:12 UTC");
    }
}
