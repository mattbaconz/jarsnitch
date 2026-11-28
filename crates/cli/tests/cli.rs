//! The exit codes are the CLI's contract with CI jobs and update scripts.

use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_jarsnitch")).args(args).output().expect("run jarsnitch")
}

fn jar(name: &str) -> String {
    format!("{}/../../fixtures/jars/{name}.jar", env!("CARGO_MANIFEST_DIR"))
}

fn code(args: &[&str]) -> i32 {
    run(args).status.code().expect("exit code")
}

#[test]
fn scan_exit_codes() {
    assert_eq!(code(&["scan", &jar("benign-plugin")]), 0);
    assert_eq!(code(&["scan", &jar("corr-download-and-run")]), 2);
    assert_eq!(code(&["scan", "does-not-exist.jar"]), 1);
    assert_eq!(code(&["scan", &jar("benign-plugin"), "does-not-exist.jar"]), 1);
    assert_eq!(code(&["scan", &jar("corr-download-and-run"), "does-not-exist.jar"]), 2, "High wins");
}

#[test]
fn scanning_nothing_is_a_failure() {
    let empty = std::env::temp_dir().join(format!("jarsnitch-empty-{}", std::process::id()));
    std::fs::create_dir_all(&empty).unwrap();
    let got = code(&["scan", empty.to_str().unwrap()]);
    std::fs::remove_dir(&empty).unwrap();
    assert_eq!(got, 1);
}

#[test]
fn diff_exit_codes() {
    assert_eq!(code(&["diff", &jar("diff-v1"), &jar("diff-v2")]), 0);
    assert_eq!(code(&["diff", &jar("benign-plugin"), &jar("corr-download-and-run")]), 2);
    assert_eq!(code(&["diff", &jar("corr-download-and-run"), &jar("benign-plugin")]), 0, "removing High is fine");
    assert_eq!(code(&["diff", &jar("diff-v1"), "does-not-exist.jar"]), 1);
    assert_eq!(code(&["diff", &jar("diff-v1")]), 1, "needs two jars");
}

#[test]
fn flags() {
    let version = run(&["--version"]);
    assert!(version.status.success());
    assert_eq!(String::from_utf8_lossy(&version.stdout).trim(), concat!("jarsnitch ", env!("CARGO_PKG_VERSION")));
    assert!(run(&["scan", "--help"]).status.success());

    let unknown = run(&["scan", &jar("benign-plugin"), "--jsn"]);
    assert_eq!(unknown.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("unknown option --jsn"));
    assert!(unknown.stdout.is_empty(), "doesn't scan anything");
}

#[test]
fn json_is_one_array_per_scan_and_one_object_per_diff() {
    let scan = run(&["scan", &jar("benign-plugin"), &jar("net-http"), "--json"]);
    let reports: serde_json::Value = serde_json::from_slice(&scan.stdout).unwrap();
    assert_eq!(reports.as_array().map(Vec::len), Some(2));

    let diff = run(&["diff", &jar("diff-v1"), &jar("diff-v2"), "--json"]);
    let diff: serde_json::Value = serde_json::from_slice(&diff.stdout).unwrap();
    assert!(diff.is_object());
}

/// A new folder in the temp dir holding copies of fixture jars.
fn folder(name: &str, jars: &[&str]) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("jarsnitch-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for j in jars {
        std::fs::copy(jar(j), dir.join(format!("{j}.jar"))).unwrap();
    }
    dir
}

#[test]
fn verify_exit_codes() {
    let dir = folder("verify", &["benign-plugin", "inject-v1"]);
    let (d, file) = (dir.to_str().unwrap(), dir.join("b.json"));
    let f = file.to_str().unwrap();
    assert_eq!(code(&["verify", d, "--file", f]), 1, "no baseline yet");
    assert_eq!(code(&["baseline", d, "--file", f]), 0);
    assert_eq!(code(&["verify", d, "--file", f]), 0);

    // The same plugin and version with code added, as if rewritten on disk.
    std::fs::copy(jar("inject-v2"), dir.join("inject-v1.jar")).unwrap();
    assert_eq!(code(&["verify", d, "--file", f]), 2);
    let out = run(&["verify", d, "--file", f, "--json"]);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let status = |file: &str| {
        v["jars"]
            .as_array()
            .unwrap()
            .iter()
            .find(|j| j["file"] == file)
            .unwrap()["status"]
            .clone()
    };
    assert_eq!(status("inject-v1.jar"), "changed");
    assert_eq!(status("benign-plugin.jar"), "unchanged");
    assert!(v["baseline"]["created"].is_string());

    std::fs::remove_file(dir.join("benign-plugin.jar")).unwrap();
    std::fs::copy(jar("inject-v1"), dir.join("inject-v1.jar")).unwrap();
    assert_eq!(code(&["verify", d, "--file", f]), 2, "missing");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn baseline_writes_to_the_current_folder() {
    let dir = folder("baseline", &["benign-plugin"]);
    let out = Command::new(env!("CARGO_BIN_EXE_jarsnitch"))
        .args(["baseline", "benign-plugin.jar"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(dir.join("jarsnitch-baseline.json").is_file());
    let empty = folder("baseline-empty", &[]);
    let f = empty.join("b.json");
    assert_eq!(
        code(&[
            "baseline",
            empty.to_str().unwrap(),
            "--file",
            f.to_str().unwrap()
        ]),
        1,
        "no jars"
    );
    assert!(!f.exists(), "nothing written");
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&empty).unwrap();
}

#[test]
fn file_and_json_only_where_they_apply() {
    assert_eq!(
        code(&["scan", &jar("benign-plugin"), "--file", "b.json"]),
        1
    );
    assert_eq!(code(&["baseline", &jar("benign-plugin"), "--json"]), 1);
}
